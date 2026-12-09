// SPDX-License-Identifier: GPL-3.0-or-later

//! Automatic selection of "good" parts of a clip based on camera motion.
//!
//! The camera orientation (from gyro integration) is sampled at a fixed rate and converted
//! to angular velocity. Two metrics are derived from it:
//! - **shake**: the high-frequency part of the angular velocity (jitter, bumps, footsteps),
//! - **pan**: the low-frequency part of the angular velocity (fast pans and whip moves).
//!
//! A sample is considered "good" when both metrics are below their thresholds.
//! Contiguous good samples form segments, short bad gaps are bridged, short segments are dropped,
//! and the best segments are returned as normalized trim ranges (0.0..1.0 of the clip duration).

use nalgebra::Vector3;
use crate::gyro_source::GyroSource;
use crate::visual_analysis::{ VisualFrame, VisualParams, VisualScores };

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AutoTrimParams {
    /// Maximum allowed shake (high-frequency rotation), in deg/s. `<= 0` means automatic (relative to the clip).
    pub max_shake: f64,
    /// Maximum allowed pan speed (low-frequency rotation), in deg/s. `<= 0` disables the pan check.
    pub max_pan_speed: f64,
    /// Minimum length of a selected range, in seconds.
    pub min_duration_s: f64,
    /// Maximum length of a selected range, in seconds. Longer segments are split. `<= 0` means unlimited.
    pub max_duration_s: f64,
    /// Bad parts shorter than this are ignored (merged into the surrounding good parts), in seconds.
    pub merge_gap_s: f64,
    /// Ignore this many seconds at the start and at the end of the clip (record button press etc).
    pub skip_edges_s: f64,
    /// Shrink every selected range by this many seconds on each side.
    pub padding_s: f64,
    /// Keep only the N best ranges. `0` means keep all.
    pub max_clips: usize,
    /// Multiplier of the clip's median shake used when `max_shake` is automatic.
    pub auto_sensitivity: f64,
    /// Also use the visual analysis (lighting, strobe, color, sharpness), when it is available
    pub use_visual: bool,
    /// With the visual analysis: keep only this percentage of the clip with the best visual score (of the parts
    /// that pass the motion checks)
    pub keep_best_percent: f64,
    pub visual: VisualParams,
}

impl Default for AutoTrimParams {
    fn default() -> Self {
        Self {
            max_shake: 0.0,
            max_pan_speed: 90.0,
            min_duration_s: 2.0,
            max_duration_s: 0.0,
            merge_gap_s: 0.3,
            skip_edges_s: 0.5,
            padding_s: 0.1,
            max_clips: 0,
            auto_sensitivity: 1.5,
            use_visual: true,
            keep_best_percent: 50.0,
            visual: VisualParams::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct AutoTrimRange {
    /// Normalized start (0..1)
    pub start: f64,
    /// Normalized end (0..1)
    pub end: f64,
    /// Average shake in this range, deg/s
    pub shake: f64,
    /// Average pan speed in this range, deg/s
    pub pan: f64,
    /// Quality score (higher is better)
    pub score: f64,
    /// Average visual score (0..1), 0 without the visual analysis
    pub visual: f64,
    /// Average lighting score (0..1)
    pub lighting: f64,
    /// Average strobe flashes per second
    pub strobe_rate: f64,
}

const SAMPLE_RATE_HZ: f64 = 100.0;

/// Sample the camera's angular velocity (deg/s) at a fixed rate over the whole video, in video time.
pub fn sample_angular_velocity(gyro: &GyroSource, duration_ms: f64) -> Vec<Vector3<f64>> {
    let dt_ms = 1000.0 / SAMPLE_RATE_HZ;
    let n = (duration_ms / dt_ms).floor() as usize;
    if n < 2 { return Vec::new(); }
    let mut out = Vec::with_capacity(n);
    let mut prev = gyro.org_quat_at_timestamp(0.0);
    for i in 1..=n {
        let q = gyro.org_quat_at_timestamp(i as f64 * dt_ms);
        let delta = prev.inverse() * q;
        out.push(delta.scaled_axis() * (SAMPLE_RATE_HZ * 180.0 / std::f64::consts::PI));
        prev = q;
    }
    out
}

fn moving_average_vec(v: &[Vector3<f64>], half: usize) -> Vec<Vector3<f64>> {
    let mut prefix = Vec::with_capacity(v.len() + 1);
    prefix.push(Vector3::zeros());
    for x in v { let last = *prefix.last().unwrap(); prefix.push(last + x); }
    (0..v.len()).map(|i| {
        let a = i.saturating_sub(half);
        let b = (i + half + 1).min(v.len());
        (prefix[b] - prefix[a]) / (b - a) as f64
    }).collect()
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

fn median(v: &[f64]) -> f64 {
    if v.is_empty() { return 0.0; }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    s[s.len() / 2]
}

/// Compute per-sample (shake, pan) metrics, in deg/s.
pub fn compute_metrics(omega: &[Vector3<f64>], sample_rate: f64) -> (Vec<f64>, Vec<f64>) {
    // Low-pass over ~0.5 s separates intentional motion (pan) from jitter (shake)
    let lp_half = ((sample_rate * 0.25).round() as usize).max(1);
    let low = moving_average_vec(omega, lp_half);
    let hf: Vec<f64> = omega.iter().zip(low.iter()).map(|(o, l)| (o - l).norm_squared()).collect();
    // RMS of the high-frequency part over ~0.5 s window
    let shake: Vec<f64> = moving_average(&hf, lp_half).into_iter().map(f64::sqrt).collect();
    let pan: Vec<f64> = low.iter().map(|x| x.norm()).collect();
    (shake, pan)
}

/// Select good ranges from per-sample metrics. Pure function, independent of the gyro source.
pub fn select_ranges(shake: &[f64], pan: &[f64], sample_rate: f64, params: &AutoTrimParams, visual: Option<&VisualScores>) -> Vec<AutoTrimRange> {
    let visual = visual.filter(|v| params.use_visual && !v.score.is_empty());
    let n = match visual { Some(v) => shake.len().min(pan.len()).min(v.score.len()), None => shake.len().min(pan.len()) };
    if n == 0 { return Vec::new(); }
    let to_samples = |s: f64| (s.max(0.0) * sample_rate).round() as usize;

    let max_shake = if params.max_shake > 0.0 {
        params.max_shake
    } else {
        // Relative threshold: anything noticeably shakier than the typical part of this clip is bad.
        // Floor at 2 deg/s so that a very steady clip is not cut into pieces by sensor noise.
        (median(&shake[..n]) * params.auto_sensitivity.max(0.1)).max(2.0)
    };

    let skip = to_samples(params.skip_edges_s);
    let mut good: Vec<bool> = (0..n).map(|i| {
        i >= skip && i + skip < n &&
        shake[i] <= max_shake &&
        (params.max_pan_speed <= 0.0 || pan[i] <= params.max_pan_speed)
    }).collect();

    // Visual: never too dark, and only the best part of what passed the motion checks
    if let Some(v) = visual {
        for i in 0..n { if v.too_dark[i] { good[i] = false; } }
        let keep = (params.keep_best_percent / 100.0).clamp(0.0, 1.0);
        if keep < 1.0 {
            // Smoothed over ~1 s, so that one frame doesn't cut a clip
            let smooth = moving_average(&v.score[..n], (sample_rate * 0.5).round() as usize);
            let mut candidates: Vec<f64> = (0..n).filter(|&i| good[i]).map(|i| smooth[i]).collect();
            if !candidates.is_empty() {
                candidates.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let idx = (((1.0 - keep) * candidates.len() as f64).floor() as usize).min(candidates.len() - 1);
                let threshold = candidates[idx];
                for i in 0..n { if smooth[i] < threshold { good[i] = false; } }
            }
        }
    }

    // Bridge short bad gaps between good parts
    let gap = to_samples(params.merge_gap_s);
    if gap > 0 {
        let mut i = 0;
        while i < n {
            if !good[i] {
                let start = i;
                while i < n && !good[i] { i += 1; }
                if start > 0 && i < n && (i - start) <= gap {
                    good[start..i].iter_mut().for_each(|x| *x = true);
                }
            } else {
                i += 1;
            }
        }
    }

    // Collect segments
    let mut segments = Vec::new();
    let mut i = 0;
    while i < n {
        if good[i] {
            let start = i;
            while i < n && good[i] { i += 1; }
            segments.push((start, i));
        } else {
            i += 1;
        }
    }

    // Split segments that are too long
    let max_len = if params.max_duration_s > 0.0 { to_samples(params.max_duration_s).max(1) } else { usize::MAX };
    let segments: Vec<(usize, usize)> = segments.into_iter().flat_map(|(s, e)| {
        let mut parts = Vec::new();
        let mut a = s;
        while e - a > max_len { parts.push((a, a + max_len)); a += max_len; }
        parts.push((a, e));
        parts
    }).collect();

    let pad = to_samples(params.padding_s);
    let min_len = to_samples(params.min_duration_s).max(1);
    let mut ranges: Vec<AutoTrimRange> = segments.into_iter().filter_map(|(s, e)| {
        let (s, e) = (s + pad, e.saturating_sub(pad));
        if e <= s || e - s < min_len { return None; }
        let len = (e - s) as f64;
        let avg_shake = shake[s..e].iter().sum::<f64>() / len;
        let avg_pan   = pan[s..e].iter().sum::<f64>() / len;
        let avg = |v: &[f64]| v[s..e].iter().sum::<f64>() / len;
        let (vis, lighting, strobe_rate) = match visual {
            Some(v) => (avg(&v.score), avg(&v.lighting), avg(&v.strobe_rate)),
            None => (0.0, 0.0, 0.0)
        };
        // Longer and steadier is better; with the visual analysis, better looking matters most
        let score = match visual {
            Some(_) => vis * (len / sample_rate).sqrt() / (1.0 + avg_shake / max_shake),
            None => (len / sample_rate) / (1.0 + avg_shake / max_shake),
        };
        Some(AutoTrimRange {
            start: s as f64 / n as f64,
            end: e as f64 / n as f64,
            shake: avg_shake,
            pan: avg_pan,
            score,
            visual: vis,
            lighting,
            strobe_rate,
        })
    }).collect();

    if params.max_clips > 0 && ranges.len() > params.max_clips {
        ranges.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
        ranges.truncate(params.max_clips);
        ranges.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
    }
    ranges
}

/// Analyze the loaded gyro data (when there is any) and the visual measurements (when given) and return the good
/// ranges, normalized to the clip duration.
pub fn auto_select(gyro: Option<&GyroSource>, duration_ms: f64, params: &AutoTrimParams, frames: Option<&[VisualFrame]>) -> Vec<AutoTrimRange> {
    let n = (duration_ms / (1000.0 / SAMPLE_RATE_HZ)).floor() as usize;
    if n < 2 { return Vec::new(); }
    let (shake, pan) = match gyro {
        Some(gyro) => compute_metrics(&sample_angular_velocity(gyro, duration_ms), SAMPLE_RATE_HZ),
        None => (vec![0.0; n], vec![0.0; n]),
    };
    let visual = frames.filter(|f| !f.is_empty()).map(|f| crate::visual_analysis::score_samples(f, shake.len(), SAMPLE_RATE_HZ, &params.visual));
    select_ranges(&shake, &pan, SAMPLE_RATE_HZ, params, visual.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> AutoTrimParams {
        AutoTrimParams { max_shake: 10.0, max_pan_speed: 60.0, min_duration_s: 1.0, merge_gap_s: 0.2, skip_edges_s: 0.0, padding_s: 0.0, ..Default::default() }
    }

    #[test]
    fn steady_clip_is_one_range() {
        let shake = vec![1.0; 1000];
        let pan = vec![5.0; 1000];
        let r = select_ranges(&shake, &pan, 100.0, &params(), None);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].start, r[0].end), (0.0, 1.0));
    }

    #[test]
    fn shaky_part_splits_clip() {
        // 0-3s good, 3-5s shaky, 5-10s good
        let shake: Vec<f64> = (0..1000).map(|i| if (300..500).contains(&i) { 50.0 } else { 1.0 }).collect();
        let pan = vec![0.0; 1000];
        let r = select_ranges(&shake, &pan, 100.0, &params(), None);
        assert_eq!(r.len(), 2);
        assert!((r[0].end - 0.3).abs() < 1e-9);
        assert!((r[1].start - 0.5).abs() < 1e-9);
    }

    #[test]
    fn short_gap_is_merged_and_short_segment_dropped() {
        // tiny 0.1 s bump at 2 s should be bridged; 0.5 s good part at the end should be dropped
        let shake: Vec<f64> = (0..1000).map(|i| if (200..210).contains(&i) || (400..950).contains(&i) { 50.0 } else { 1.0 }).collect();
        let pan = vec![0.0; 1000];
        let r = select_ranges(&shake, &pan, 100.0, &params(), None);
        assert_eq!(r.len(), 1);
        assert!((r[0].start - 0.0).abs() < 1e-9 && (r[0].end - 0.4).abs() < 1e-9);
    }

    #[test]
    fn fast_pan_is_rejected_and_max_clips_respected() {
        let shake = vec![1.0; 1000];
        let pan: Vec<f64> = (0..1000).map(|i| if (200..300).contains(&i) || (600..700).contains(&i) { 200.0 } else { 0.0 }).collect();
        let mut p = params();
        assert_eq!(select_ranges(&shake, &pan, 100.0, &p, None).len(), 3);
        p.max_clips = 2;
        let r = select_ranges(&shake, &pan, 100.0, &p, None);
        assert_eq!(r.len(), 2);
        assert!(r[0].start < r[1].start);
    }

    #[test]
    fn visual_keeps_best_and_rejects_dark() {
        let shake = vec![1.0; 1000];
        let pan = vec![0.0; 1000];
        // 0-3 s dark, 3-6 s ok, 6-10 s best
        let score: Vec<f64> = (0..1000).map(|i| if i < 300 { 0.0 } else if i < 600 { 0.4 } else { 0.9 }).collect();
        let v = VisualScores {
            too_dark: (0..1000).map(|i| i < 300).collect(),
            lighting: score.clone(), strobe: score.clone(), strobe_rate: vec![0.0; 1000], color: score.clone(), sharpness: score.clone(),
            score,
        };
        let mut p = params();
        p.keep_best_percent = 100.0;
        let r = select_ranges(&shake, &pan, 100.0, &p, Some(&v));
        assert_eq!(r.len(), 1);
        assert!((r[0].start - 0.3).abs() < 1e-9);
        p.keep_best_percent = 50.0;
        let r = select_ranges(&shake, &pan, 100.0, &p, Some(&v));
        assert_eq!(r.len(), 1);
        assert!(r[0].start >= 0.6 && r[0].start <= 0.66, "{}", r[0].start);
        // Without use_visual it is ignored
        p.use_visual = false;
        assert_eq!(select_ranges(&shake, &pan, 100.0, &p, Some(&v))[0].start, 0.0);
    }

    #[test]
    fn long_segment_split() {
        let shake = vec![1.0; 1000];
        let pan = vec![0.0; 1000];
        let mut p = params();
        p.max_duration_s = 4.0;
        let r = select_ranges(&shake, &pan, 100.0, &p, None);
        assert_eq!(r.len(), 3); // 4 + 4 + 2
    }

    #[test]
    fn metrics_separate_pan_and_shake() {
        // constant pan of 30 deg/s around Y, plus 20 Hz jitter of +-20 deg/s around X
        let omega: Vec<Vector3<f64>> = (0..1000).map(|i| {
            let jitter = if i >= 500 { if i % 5 < 2 { 20.0 } else { -20.0 } } else { 0.0 };
            Vector3::new(jitter, 30.0, 0.0)
        }).collect();
        let (shake, pan) = compute_metrics(&omega, 100.0);
        assert!(shake[250] < 1.0);
        assert!(shake[750] > 10.0);
        assert!((pan[250] - 30.0).abs() < 1.0);
    }
}
