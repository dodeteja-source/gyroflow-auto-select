// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as QQC

import "components/"

// Automatically selects the steady ("good") parts of the clip as trim ranges,
// based on the camera motion from the gyro data.
Modal {
    id: root;
    widthRatio: isMobile? 0.95 : 0.4;
    iconType: Modal.NoIcon;
    text: qsTr("Automatically select the good parts of the clip");

    property var timeline: null;
    property var result: null;

    function getParams(): var {
        return {
            max_shake:        autoShake.checked? 0.0 : maxShake.value,
            auto_sensitivity: sensitivity.value,
            max_pan_speed:    maxPan.value,
            min_duration_s:   minDuration.value,
            max_duration_s:   maxDuration.value,
            merge_gap_s:      mergeGap.value,
            skip_edges_s:     skipEdges.value,
            padding_s:        padding.value,
            max_clips:        Math.round(maxClips.value)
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
        if (p.hasOwnProperty("auto_shake"))        autoShake.checked  = p.auto_shake;
        if (p.hasOwnProperty("max_shake_manual"))  maxShake.value     = p.max_shake_manual;
        if (p.hasOwnProperty("auto_sensitivity"))  sensitivity.value  = p.auto_sensitivity;
        if (p.hasOwnProperty("max_pan_speed"))     maxPan.value       = p.max_pan_speed;
        if (p.hasOwnProperty("min_duration_s"))    minDuration.value  = p.min_duration_s;
        if (p.hasOwnProperty("max_duration_s"))    maxDuration.value  = p.max_duration_s;
        if (p.hasOwnProperty("merge_gap_s"))       mergeGap.value     = p.merge_gap_s;
        if (p.hasOwnProperty("skip_edges_s"))      skipEdges.value    = p.skip_edges_s;
        if (p.hasOwnProperty("padding_s"))         padding.value      = p.padding_s;
        if (p.hasOwnProperty("max_clips"))         maxClips.value     = p.max_clips;
        if (p.hasOwnProperty("export_separately")) exportSeparately.checked = p.export_separately;
    }
    function analyze(): void {
        result = JSON.parse(controller.auto_select_trim_ranges(JSON.stringify(getParams())));
        const n = result.ranges.length;
        if (n == 0) {
            summary.text = qsTr("No steady parts found. Try increasing the sensitivity / max shake, or lowering the minimum duration.");
            return;
        }
        let total = 0;
        for (const [s, e] of result.ranges) total += (e - s);
        const totalS = (total * timeline.durationMs / 1000).toFixed(1);
        summary.text = qsTr("Found %1 good parts, %2 s in total (%3% of the clip).").arg(n).arg(totalS).arg((total * 100).toFixed(0));
    }

    Component.onCompleted: { loadParams(); Qt.callLater(analyze); }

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
        root.opened = false;
        window.isDialogOpened = false;
        root.destroy(1000);
    }
}
