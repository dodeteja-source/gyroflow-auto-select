// SPDX-License-Identifier: GPL-3.0-or-later

//! Per-frame visual measurements used by the automatic trim selection (`auto_trim`).
//!
//! Every frame of the clip is decoded at a small size and measured once (`analyze_frame`).
//! The measurements are then turned into per-sample scores (`score_samples`) on the same 100 Hz grid
//! the motion analysis uses, so changing the selection settings doesn't need to decode the video again.
//!
//! Scores (each 0..1, higher is better):
//! - **lighting**: how well lit the scene is (brightness and contrast, minus blown out areas), relative to the clip
//! - **strobe**: how much flashing light there is (rate of short brightness flashes)
//! - **color**: how colorful the image is (Hasler & Süsstrunk colorfulness), relative to the clip
//! - **sharpness**: how sharp the image is (variance of the Laplacian, low when blurred), relative to the clip

#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VisualFrame {
    pub timestamp_ms: f64,
    /// Mean luma, 0..1
    pub luma: f32,
    /// Standard deviation of luma, 0..1
    pub contrast: f32,
    /// Fraction of pixels that are almost black
    pub dark: f32,
    /// Fraction of pixels that are almost white (blown out)
    pub blown: f32,
    /// Colorfulness (Hasler & Süsstrunk), 0..~1
    pub colorfulness: f32,
    /// Variance of the Laplacian of luma
    pub sharpness: f32,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct VisualParams {
    pub weight_lighting: f64,
    pub weight_strobe: f64,
    pub weight_color: f64,
    pub weight_sharpness: f64,
    /// Parts darker than this mean luma (0..1) are never selected
    pub min_brightness: f64,
    /// Flashes per second at which the strobe score is full
    pub strobe_full_rate: f64,
}

impl Default for VisualParams {
    fn default() -> Self {
        Self {
            weight_lighting: 1.0,
            weight_strobe: 2.0,
            weight_color: 0.5,
            weight_sharpness: 0.5,
            min_brightness: 0.06,
            strobe_full_rate: 3.0,
        }
    }
}

/// Per-sample visual scores, on a regular grid of `sample_rate` Hz from the start of the clip
#[derive(Debug, Clone, Default)]
pub struct VisualScores {
    pub score: Vec<f64>,
    pub lighting: Vec<f64>,
    pub strobe: Vec<f64>,
    /// Strobe flashes per second
    pub strobe_rate: Vec<f64>,
    pub color: Vec<f64>,
    pub sharpness: Vec<f64>,
    pub too_dark: Vec<bool>,
}

/// Measure one frame. `pixels` is packed RGB24 with the given stride.
pub fn analyze_frame(timestamp_ms: f64, width: usize, height: usize, stride: usize, pixels: &[u8]) -> VisualFrame {
    if width < 3 || height < 3 || pixels.len() < stride * (height - 1) + width * 3 {
        return VisualFrame { timestamp_ms, ..Default::default() };
    }
    let n = (width * height) as f64;
    let mut luma = vec![0f32; width * height];
    let (mut sum, mut sum2) = (0f64, 0f64);
    let (mut dark, mut blown) = (0usize, 0usize);
    let (mut rg_sum, mut rg_sum2, mut yb_sum, mut yb_sum2) = (0f64, 0f64, 0f64, 0f64);
    for y in 0..height {
        let row = &pixels[y * stride..y * stride + width * 3];
        for x in 0..width {
            let (r, g, b) = (row[x * 3] as f64, row[x * 3 + 1] as f64, row[x * 3 + 2] as f64);
            let l = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0;
            luma[y * width + x] = l as f32;
            sum += l;
            sum2 += l * l;
            if l < 0.04 { dark += 1; }
            if l > 0.96 { blown += 1; }
            let rg = (r - g) / 255.0;
            let yb = (0.5 * (r + g) - b) / 255.0;
            rg_sum += rg; rg_sum2 += rg * rg;
            yb_sum += yb; yb_sum2 += yb * yb;
        }
    }
    let mean = sum / n;
    let var = (sum2 / n - mean * mean).max(0.0);
    let std_of = |s: f64, s2: f64| { let m = s / n; ((s2 / n - m * m).max(0.0).sqrt(), m) };
    let (rg_std, rg_mean) = std_of(rg_sum, rg_sum2);
    let (yb_std, yb_mean) = std_of(yb_sum, yb_sum2);
    let colorfulness = (rg_std * rg_std + yb_std * yb_std).sqrt() + 0.3 * (rg_mean * rg_mean + yb_mean * yb_mean).sqrt();

    let (mut lsum, mut lsum2, mut ln) = (0f64, 0f64, 0f64);
    for y in 1..height - 1 {
        for x in 1..width - 1 {
            let i = y * width + x;
            let lap = (luma[i - 1] + luma[i + 1] + luma[i - width] + luma[i + width] - 4.0 * luma[i]) as f64;
            lsum += lap; lsum2 += lap * lap; ln += 1.0;
        }
    }
    let lmean = lsum / ln;
    let sharpness = (lsum2 / ln - lmean * lmean).max(0.0);

    VisualFrame {
        timestamp_ms,
        luma: mean as f32,
        contrast: var.sqrt() as f32,
        dark: (dark as f64 / n) as f32,
        blown: (blown as f64 / n) as f32,
        colorfulness: colorfulness as f32,
        sharpness: sharpness as f32,
    }
}

fn moving_average(v: &[f64], half: usize) -> Vec<f64> {
    let mut prefix = Vec::with_capacity(v.len() + 1);
    prefix.push(0.0);
    for x in v { let last = *prefix.last().unwrap(); prefix.push(last + x); }
    (0..v.len()).map(|i| {
        let a = i.saturating_sub(half);
        let b = (i + half + 1).min(v.len());
        (prefix[b] - prefix[a]) / (b - a) as f64
    }).collect()
}

/// Percentile rank (0..1) of every value within the clip
fn percentile_rank(v: &[f64]) -> Vec<f64> {
    if v.len() < 2 { return vec![0.5; v.len()]; }
    let mut sorted = v.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = (sorted.len() - 1) as f64;
    v.iter().map(|x| {
        let lo = sorted.partition_point(|s| s < x);
        let hi = sorted.partition_point(|s| s <= x);
        ((lo + hi.saturating_sub(1)) as f64 / 2.0) / n
    }).collect()
}

/// Strobe flashes: rising edges of the high-passed luma. Returns flashes per second around every frame.
pub fn strobe_rate(luma: &[f64], fps: f64) -> Vec<f64> {
    let n = luma.len();
    if n < 3 || fps <= 0.0 { return vec![0.0; n]; }
    let base = moving_average(luma, ((fps * 0.25).round() as usize).max(1));
    let mut events = vec![0.0; n];
    let mut above = false;
    for i in 0..n {
        let hp = luma[i] - base[i];
        // A flash is a jump of at least 8% of the surrounding brightness (and at least 2% absolute)
        let thr = (0.08 * base[i]).max(0.02);
        let now_above = hp > thr;
        if now_above && !above { events[i] = 1.0; }
        // Hysteresis, so the noise around the threshold isn't counted as several flashes
        above = if above { hp > thr * 0.5 } else { now_above };
    }
    let half = ((fps * 0.5).round() as usize).max(1);
    moving_average(&events, half).into_iter().map(|x| x * fps).collect()
}

/// Turn the per-frame measurements into per-sample scores on a `sample_rate` Hz grid of `n_samples` samples
pub fn score_samples(frames: &[VisualFrame], n_samples: usize, sample_rate: f64, params: &VisualParams) -> VisualScores {
    if frames.is_empty() || n_samples == 0 { return VisualScores::default(); }
    let mut frames = frames.to_vec();
    frames.sort_by(|a, b| a.timestamp_ms.partial_cmp(&b.timestamp_ms).unwrap_or(std::cmp::Ordering::Equal));

    let fps = if frames.len() > 1 {
        let mut d: Vec<f64> = frames.windows(2).map(|w| w[1].timestamp_ms - w[0].timestamp_ms).filter(|x| *x > 0.0).collect();
        d.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        if d.is_empty() { 30.0 } else { 1000.0 / d[d.len() / 2] }
    } else { 30.0 };
    let half_s = |s: f64| ((fps * s).round() as usize).max(1);

    let get = |f: fn(&VisualFrame) -> f32| frames.iter().map(|x| f(x) as f64).collect::<Vec<f64>>();
    let luma = get(|x| x.luma);
    let luma_avg = moving_average(&luma, half_s(0.5));
    let contrast = moving_average(&get(|x| x.contrast), half_s(0.5));
    let blown = moving_average(&get(|x| x.blown), half_s(0.5));
    let dark = moving_average(&get(|x| x.dark), half_s(0.5));

    // Well lit: bright with contrast, not blown out, not mostly black. Strobes are averaged over the window,
    // so a strobe lit scene counts as lit, not as alternating dark and blown out frames.
    let lighting_raw: Vec<f64> = (0..frames.len()).map(|i| {
        let exposure = (luma_avg[i] / 0.45).min(1.0) - (luma_avg[i] - 0.7).max(0.0);
        exposure * (0.5 + contrast[i].min(0.3) / 0.3 * 0.5) * (1.0 - blown[i]) * (1.0 - 0.5 * dark[i])
    }).collect();
    let lighting = percentile_rank(&lighting_raw);

    let rate = strobe_rate(&luma, fps);
    let full = params.strobe_full_rate.max(0.1);
    let strobe: Vec<f64> = rate.iter().map(|r| (r / full).min(1.0)).collect();

    let color = percentile_rank(&moving_average(&get(|x| x.colorfulness), half_s(0.5)));
    let sharpness = percentile_rank(&moving_average(&get(|x| x.sharpness), half_s(0.25)));

    let w = [params.weight_lighting.max(0.0), params.weight_strobe.max(0.0), params.weight_color.max(0.0), params.weight_sharpness.max(0.0)];
    let wsum: f64 = w.iter().sum();
    let score_f: Vec<f64> = (0..frames.len()).map(|i| {
        if wsum <= 0.0 { return 1.0; }
        (w[0] * lighting[i] + w[1] * strobe[i] + w[2] * color[i] + w[3] * sharpness[i]) / wsum
    }).collect();

    let mut out = VisualScores::default();
    let mut fi = 0;
    for s in 0..n_samples {
        let t = s as f64 * 1000.0 / sample_rate;
        while fi + 1 < frames.len() && frames[fi + 1].timestamp_ms <= t { fi += 1; }
        out.score.push(score_f[fi]);
        out.lighting.push(lighting[fi]);
        out.strobe.push(strobe[fi]);
        out.strobe_rate.push(rate[fi]);
        out.color.push(color[fi]);
        out.sharpness.push(sharpness[fi]);
        out.too_dark.push(luma_avg[fi] < params.min_brightness);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: usize, h: usize, rgb: [u8; 3]) -> Vec<u8> {
        (0..w * h).flat_map(|_| rgb).collect()
    }

    #[test]
    fn frame_measurements() {
        let black = analyze_frame(0.0, 16, 16, 48, &solid(16, 16, [0, 0, 0]));
        assert!(black.luma < 0.01 && black.dark > 0.99);
        let white = analyze_frame(0.0, 16, 16, 48, &solid(16, 16, [255, 255, 255]));
        assert!(white.luma > 0.99 && white.blown > 0.99 && white.sharpness < 1e-9);
        let red = analyze_frame(0.0, 16, 16, 48, &solid(16, 16, [255, 0, 0]));
        let gray = analyze_frame(0.0, 16, 16, 48, &solid(16, 16, [128, 128, 128]));
        assert!(red.colorfulness > gray.colorfulness + 0.1);
        // checkerboard is sharp
        let checker: Vec<u8> = (0..16 * 16).flat_map(|i| if (i % 16 + i / 16) % 2 == 0 { [255u8; 3] } else { [0u8; 3] }).collect();
        assert!(analyze_frame(0.0, 16, 16, 48, &checker).sharpness > gray.sharpness + 0.1);
    }

    #[test]
    fn strobe_is_detected() {
        // 30 fps, 10 s. First 5 s steady light, then 5 Hz strobe (bright frame every 6 frames)
        let luma: Vec<f64> = (0..300).map(|i| if i >= 150 && i % 6 == 0 { 0.8 } else { 0.2 }).collect();
        let rate = strobe_rate(&luma, 30.0);
        assert!(rate[60] < 0.5, "steady part: {}", rate[60]);
        assert!((rate[225] - 5.0).abs() < 1.1, "strobe part: {}", rate[225]);
    }

    #[test]
    fn scores_prefer_strobe_and_light() {
        // 30 fps, 12 s: 0-4 s dark, 4-8 s lit, 8-12 s lit with strobe
        let frames: Vec<VisualFrame> = (0..360).map(|i| {
            let t = i as f64 * 1000.0 / 30.0;
            let (luma, contrast) = if i < 120 { (0.03, 0.02) } else if i >= 240 && i % 6 == 0 { (0.75, 0.25) } else { (0.3, 0.15) };
            VisualFrame { timestamp_ms: t, luma, contrast, dark: if i < 120 { 0.9 } else { 0.1 }, blown: 0.0, colorfulness: 0.2, sharpness: 0.01 }
        }).collect();
        let s = score_samples(&frames, 1200, 100.0, &VisualParams::default());
        assert_eq!(s.score.len(), 1200);
        assert!(s.too_dark[200] && !s.too_dark[600] && !s.too_dark[1000]);
        assert!(s.score[1000] > s.score[600], "{} {}", s.score[1000], s.score[600]);
        assert!(s.score[600] > s.score[200]);
        assert!(s.strobe[1000] > 0.9 && s.strobe[600] < 0.1);
    }
}
