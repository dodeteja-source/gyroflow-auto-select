// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as QQC

import "components/"

// Automatically selects the good parts of the clip as trim ranges, based on the camera motion from the gyro data
// and, after "Analyze video", on the picture itself: lighting, strobe lights, colors and sharpness.
Modal {
    id: root;
    widthRatio: isMobile? 0.95 : 0.45;
    iconType: Modal.NoIcon;
    text: qsTr("Automatically select the good parts of the clip");

    property var timeline: null;
    property var result: null;
    property bool hasVisual: controller.has_visual_analysis();
    property bool analyzing: false;
    property real analyzeProgress: 0;
    property string statusMessage: "";

    function getParams(): var {
        return {
            max_shake:         autoShake.checked? 0.0 : maxShake.value,
            auto_sensitivity:  sensitivity.value,
            max_pan_speed:     maxPan.value,
            min_duration_s:    minDuration.value,
            max_duration_s:    maxDuration.value,
            merge_gap_s:       mergeGap.value,
            skip_edges_s:      skipEdges.value,
            padding_s:         padding.value,
            max_clips:         Math.round(maxClips.value),
            use_visual:        useVisual.checked,
            keep_best_percent: keepBest.value,
            visual: {
                weight_lighting:  wLighting.value,
                weight_strobe:    wStrobe.value,
                weight_color:     wColor.value,
                weight_sharpness: wSharpness.value,
                min_brightness:   minBrightness.value / 100.0,
                strobe_full_rate: 3.0
            }
        };
    }
    function saveParams(): void {
        const p = getParams();
        p.auto_shake = autoShake.checked;
        p.max_shake_manual = maxShake.value;
        p.export_separately = exportSeparately.checked;
        settings.setValue("autoTrimParams", JSON.stringify(p));
    }
    function loadParams(): void {
        let p = { };
        try { p = JSON.parse(settings.value("autoTrimParams", "{}")); } catch (e) { }
        const set = (key, field) => { if (p.hasOwnProperty(key)) field.value = p[key]; };
        if (p.hasOwnProperty("auto_shake")) autoShake.checked = p.auto_shake;
        set("max_shake_manual", maxShake);
        set("auto_sensitivity", sensitivity);
        set("max_pan_speed", maxPan);
        set("min_duration_s", minDuration);
        set("max_duration_s", maxDuration);
        set("merge_gap_s", mergeGap);
        set("skip_edges_s", skipEdges);
        set("padding_s", padding);
        set("max_clips", maxClips);
        set("keep_best_percent", keepBest);
        if (p.hasOwnProperty("use_visual")) useVisual.checked = p.use_visual;
        if (p.hasOwnProperty("export_separately")) exportSeparately.checked = p.export_separately;
        if (p.visual) {
            if (p.visual.hasOwnProperty("weight_lighting"))  wLighting.value  = p.visual.weight_lighting;
            if (p.visual.hasOwnProperty("weight_strobe"))    wStrobe.value    = p.visual.weight_strobe;
            if (p.visual.hasOwnProperty("weight_color"))     wColor.value     = p.visual.weight_color;
            if (p.visual.hasOwnProperty("weight_sharpness")) wSharpness.value = p.visual.weight_sharpness;
            if (p.visual.hasOwnProperty("min_brightness"))   minBrightness.value = p.visual.min_brightness * 100.0;
        }
    }
    function formatTime(fract: real): string {
        const s = Math.max(0, fract * timeline.durationMs / 1000);
        const m = Math.floor(s / 60);
        return m + ":" + (s - m * 60).toFixed(1).padStart(4, "0");
    }
    function analyze(): void {
        if (!timeline) return;
        result = JSON.parse(controller.auto_select_trim_ranges(JSON.stringify(getParams())));
        const n = result.ranges.length;
        if (n == 0) {
            summary.text = qsTr("No good parts found. Try a higher sensitivity, a higher \"keep the best\" percentage or a shorter minimum duration.");
            details.text = "";
            return;
        }
        let total = 0;
        for (const [s, e] of result.ranges) total += (e - s);
        const totalS = (total * timeline.durationMs / 1000).toFixed(1);
        summary.text = qsTr("Found %1 good parts, %2 s in total (%3% of the clip).").arg(n).arg(totalS).arg((total * 100).toFixed(0));

        const visual = useVisual.checked && hasVisual;
        let lines = [];
        for (let i = 0; i < result.details.length; ++i) {
            const d = result.details[i];
            let line = (i + 1) + ".  " + formatTime(d.start) + " – " + formatTime(d.end);
            if (visual) {
                line += "   " + qsTr("quality %1%").arg((d.visual * 100).toFixed(0));
                line += "   " + qsTr("light %1%").arg((d.lighting * 100).toFixed(0));
                line += "   " + qsTr("strobe %1/s").arg(d.strobe_rate.toFixed(1));
            }
            line += "   " + qsTr("shake %1°/s").arg(d.shake.toFixed(1));
            lines.push(line);
        }
        details.text = lines.join("\n");
    }

    Component.onCompleted: { loadParams(); Qt.callLater(analyze); }
    Component.onDestruction: { if (analyzing) controller.cancel_visual_analysis(); }

    Connections {
        target: controller;
        function onVisual_analysis_progress(progress: real): void {
            root.analyzeProgress = progress;
        }
        function onVisual_analysis_finished(ok: bool, message: string): void {
            root.analyzing = false;
            root.hasVisual = controller.has_visual_analysis();
            if (!ok && message != "Cancelled") {
                root.statusMessage = qsTr("Analysis failed: %1").arg(message);
            }
            Qt.callLater(root.analyze);
        }
    }

    // ---------------- Picture ----------------
    BasicText {
        width: parent.width;
        text: qsTr("Picture: lighting, strobe, colors, sharpness");
        font.bold: true;
    }
    CheckBox {
        id: useVisual;
        checked: true;
        text: qsTr("Use the picture analysis");
        onCheckedChanged: Qt.callLater(root.analyze);
    }
    Item {
        width: parent.width;
        height: analyzeBtn.height;
        Button {
            id: analyzeBtn;
            text: root.analyzing? qsTr("Cancel") : root.hasVisual? qsTr("Analyze video again") : qsTr("Analyze video");
            iconName: root.analyzing? "close" : "search";
            onClicked: {
                if (root.analyzing) {
                    controller.cancel_visual_analysis();
                } else {
                    root.analyzing = true;
                    root.analyzeProgress = 0;
                    root.statusMessage = "";
                    controller.analyze_visuals();
                }
            }
        }
        QQC.ProgressBar {
            anchors.left: analyzeBtn.right;
            anchors.leftMargin: 10 * dpiScale;
            anchors.right: parent.right;
            anchors.verticalCenter: parent.verticalCenter;
            visible: root.analyzing;
            value: root.analyzeProgress;
        }
        BasicText {
            id: visualStatus;
            anchors.left: analyzeBtn.right;
            anchors.leftMargin: 10 * dpiScale;
            anchors.right: parent.right;
            anchors.verticalCenter: parent.verticalCenter;
            visible: !root.analyzing;
            wrapMode: Text.WordWrap;
            color: root.hasVisual && !root.statusMessage? styleTextColor : "#f6a10c";
            text: root.statusMessage || (root.hasVisual? qsTr("Analyzed") : qsTr("Not analyzed yet: only the motion is used"));
        }
    }
    Label {
        position: Label.LeftPosition;
        text: qsTr("Keep the best");
        enabled: useVisual.checked;
        SliderWithField { id: keepBest; from: 5; to: 100; value: 50; defaultValue: 50; precision: 0; unit: "%"; width: parent.width; onValueChanged: Qt.callLater(root.analyze); }
    }
    Label {
        position: Label.LeftPosition;
        text: qsTr("Strobe light importance");
        enabled: useVisual.checked;
        SliderWithField { id: wStrobe; from: 0; to: 5; value: 2; defaultValue: 2; precision: 1; width: parent.width; onValueChanged: Qt.callLater(root.analyze); }
    }
    Label {
        position: Label.LeftPosition;
        text: qsTr("Lighting importance");
        enabled: useVisual.checked;
        SliderWithField { id: wLighting; from: 0; to: 5; value: 1; defaultValue: 1; precision: 1; width: parent.width; onValueChanged: Qt.callLater(root.analyze); }
    }
    Label {
        position: Label.LeftPosition;
        text: qsTr("Color importance");
        enabled: useVisual.checked;
        SliderWithField { id: wColor; from: 0; to: 5; value: 0.5; defaultValue: 0.5; precision: 1; width: parent.width; onValueChanged: Qt.callLater(root.analyze); }
    }
    Label {
        position: Label.LeftPosition;
        text: qsTr("Sharpness importance");
        enabled: useVisual.checked;
        SliderWithField { id: wSharpness; from: 0; to: 5; value: 0.5; defaultValue: 0.5; precision: 1; width: parent.width; onValueChanged: Qt.callLater(root.analyze); }
    }
    Label {
        position: Label.LeftPosition;
        text: qsTr("Too dark below");
        enabled: useVisual.checked;
        SliderWithField { id: minBrightness; from: 0; to: 30; value: 6; defaultValue: 6; precision: 0; unit: "%"; width: parent.width; onValueChanged: Qt.callLater(root.analyze); }
    }

    // ---------------- Motion ----------------
    BasicText {
        width: parent.width;
        text: qsTr("Motion (gyro)");
        font.bold: true;
    }
    Label {
        position: Label.LeftPosition;
        text: qsTr("Automatic shake threshold");
        CheckBox { id: autoShake; checked: true; text: ""; onCheckedChanged: Qt.callLater(root.analyze); tooltip: qsTr("Threshold relative to the typical shake of this clip"); }
    }
    Label {
        position: Label.LeftPosition;
        text: qsTr("Sensitivity");
        visible: autoShake.checked;
        SliderWithField { id: sensitivity; from: 0.5; to: 5.0; value: 1.5; defaultValue: 1.5; precision: 2; width: parent.width; onValueChanged: Qt.callLater(root.analyze); }
    }
    Label {
        position: Label.LeftPosition;
        text: qsTr("Max shake");
        visible: !autoShake.checked;
        NumberField { id: maxShake; value: 15; defaultValue: 15; precision: 1; unit: qsTr("°/s"); width: parent.width; onValueChanged: Qt.callLater(root.analyze); }
    }
    Label {
        position: Label.LeftPosition;
        text: qsTr("Max pan speed");
        NumberField { id: maxPan; value: 90; defaultValue: 90; precision: 0; unit: qsTr("°/s"); width: parent.width; tooltip: qsTr("0 = don't reject fast pans"); onValueChanged: Qt.callLater(root.analyze); }
    }

    // ---------------- Clips ----------------
    BasicText {
        width: parent.width;
        text: qsTr("Clips");
        font.bold: true;
    }
    Label {
        position: Label.LeftPosition;
        text: qsTr("Min clip duration");
        NumberField { id: minDuration; value: 2; defaultValue: 2; precision: 1; unit: qsTr("s"); width: parent.width; onValueChanged: Qt.callLater(root.analyze); }
    }
    Label {
        position: Label.LeftPosition;
        text: qsTr("Max clip duration");
        NumberField { id: maxDuration; value: 0; defaultValue: 0; precision: 1; unit: qsTr("s"); width: parent.width; tooltip: qsTr("0 = unlimited. Longer parts are split into multiple clips."); onValueChanged: Qt.callLater(root.analyze); }
    }
    Label {
        position: Label.LeftPosition;
        text: qsTr("Ignore bumps shorter than");
        NumberField { id: mergeGap; value: 0.3; defaultValue: 0.3; precision: 2; unit: qsTr("s"); width: parent.width; onValueChanged: Qt.callLater(root.analyze); }
    }
    Label {
        position: Label.LeftPosition;
        text: qsTr("Skip start/end of the clip");
        NumberField { id: skipEdges; value: 0.5; defaultValue: 0.5; precision: 2; unit: qsTr("s"); width: parent.width; onValueChanged: Qt.callLater(root.analyze); }
    }
    Label {
        position: Label.LeftPosition;
        text: qsTr("Padding");
        NumberField { id: padding; value: 0.1; defaultValue: 0.1; precision: 2; unit: qsTr("s"); width: parent.width; tooltip: qsTr("Shrink every clip by this amount on each side"); onValueChanged: Qt.callLater(root.analyze); }
    }
    Label {
        position: Label.LeftPosition;
        text: qsTr("Max number of clips");
        NumberField { id: maxClips; value: 0; defaultValue: 0; precision: 0; width: parent.width; tooltip: qsTr("0 = all. Otherwise only the best clips are kept."); onValueChanged: Qt.callLater(root.analyze); }
    }
    CheckBox {
        id: exportSeparately;
        checked: true;
        text: qsTr("Export each part as a separate clip");
    }
    BasicText {
        id: summary;
        width: parent.width;
        wrapMode: Text.WordWrap;
        horizontalAlignment: Text.AlignHCenter;
        font.bold: true;
    }
    BasicText {
        id: details;
        width: parent.width;
        wrapMode: Text.WordWrap;
        font.family: "monospace";
        font.pixelSize: 11 * dpiScale;
        visible: text.length > 0;
    }

    buttons: [qsTr("Apply"), qsTr("Cancel")];
    accentButton: 0;
    onClicked: (index) => {
        if (index == 0) {
            analyze();
            if (result && result.ranges.length > 0) {
                saveParams();
                timeline.prevTrimRanges = [];
                timeline.setTrimRanges(result.ranges);
                const exp = window.exportSettings;
                if (exp && exp.exportTrimsSeparately) {
                    exp.exportTrimsSeparately.checked = exportSeparately.checked;
                }
            }
        }
        if (root.analyzing) controller.cancel_visual_analysis();
        root.opened = false;
        window.isDialogOpened = false;
        root.destroy(1000);
    }
}
