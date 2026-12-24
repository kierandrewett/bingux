import QtQuick
import Quickshell

Item {
    id: root
    property var windows: []
    property bool launching: false
    property real launchCompletion: launching ? 0 : 1
    Behavior on launchCompletion {
        enabled: !root.launching
        NumberAnimation {
            duration: Theme.reducedMotion ? 0 : 260
            easing.type: Easing.OutCubic
        }
    }
    readonly property int windowCount: windows.length
    readonly property int visibleCount: Math.min(4, windowCount)
    readonly property int effectiveFirstVisibleIndex: Math.min(firstVisibleIndex, Math.max(0, windowCount - visibleCount))
    // The window in front: it has the keyboard and it is on screen. A minimised window can still hold the keyboard for a moment (the
    // compositor hands it on a turn later, or not at all when the flag was written alone), and a dot that stays the accent pill
    // for a window that is not on screen says the opposite of what the window is doing.
    function inFront(window) {
        return !!window && window.activated === true && window.minimized !== true;
    }
    readonly property int activeIndex: {
        for (let i = 0; i < windows.length; i++) {
            if (root.inFront(windows[i]))
                return i;
        }
        return -1;
    }
    property int firstVisibleIndex: 0
    readonly property bool moreBefore: effectiveFirstVisibleIndex > 0
    readonly property bool moreAfter: effectiveFirstVisibleIndex + visibleCount < windowCount
    property real scrollOffset: -effectiveFirstVisibleIndex * 8 - (activeIndex >= 0 && activeIndex < effectiveFirstVisibleIndex ? 10 : 0)
    Behavior on scrollOffset {
        enabled: !Theme.reducedMotion && root.windowCount > root.visibleCount
        NumberAnimation {
            duration: Theme.reducedMotion ? 0 : (240)
            easing.type: Easing.OutQuart
        }
    }
    implicitWidth: launching ? 28 : visibleCount > 0 ? visibleCount * 8 + 10 + (activeIndex >= effectiveFirstVisibleIndex && activeIndex < effectiveFirstVisibleIndex + visibleCount ? 10 : 0) : 0
    implicitHeight: 8
    visible: width > 0
    Behavior on implicitWidth {
        NumberAnimation {
            duration: Theme.reducedMotion ? 0 : 220
            easing.type: Easing.OutCubic
        }
    }
    Accessible.role: Accessible.StaticText
    Accessible.name: launching ? "Opening window" : windowCount + " windows" + (activeIndex >= 0 ? ", window " + (activeIndex + 1) + " active" : "")

    function revealActiveWindow() {
        let start = Math.min(effectiveFirstVisibleIndex, Math.max(0, windowCount - 4));
        if (activeIndex >= 0) {
            if (activeIndex < start)
                start = activeIndex;
            else if (activeIndex >= start + 4)
                start = activeIndex - 3;
        }
        firstVisibleIndex = start;
    }
    onActiveIndexChanged: revealActiveWindow()
    onWindowCountChanged: revealActiveWindow()
    Component.onCompleted: revealActiveWindow()

    Rectangle {
        id: loadingPill
        anchors.centerIn: parent
        width: 16
        height: 6
        radius: 3
        color: Qt.alpha(Theme.accent, 0.25 + 0.75 * root.launchCompletion)
        opacity: 1 - Math.max(0, (root.launchCompletion - 0.65) / 0.35)
        visible: opacity > 0
        property real phase: 0
        NumberAnimation on phase {
            from: 0
            to: 1
            duration: Theme.reducedMotion ? 0 : 750
            loops: Animation.Infinite
            running: root.launching && root.visible && !Theme.reducedMotion
        }
        Rectangle {
            // Grow into the track, then shrink out at the other end.
            readonly property real head: Theme.reducedMotion ? 0.7 : Math.min(1, loadingPill.phase * 1.65)
            readonly property real tail: Theme.reducedMotion ? 0.3 : Math.max(0, (loadingPill.phase - 0.35) / 0.65)
            readonly property real inset: 1 - root.launchCompletion
            readonly property real fillHead: head + (1 - head) * root.launchCompletion
            readonly property real fillTail: tail * (1 - root.launchCompletion)
            x: inset + fillTail * (parent.width - 2 * inset)
            y: inset
            width: Math.max(0, (fillHead - fillTail) * (parent.width - 2 * inset))
            height: parent.height - 2 * inset
            radius: height / 2
            color: Theme.accent
        }
    }

    Item {
        id: stripViewport
        x: 5
        width: Math.max(0, root.width - 10)
        height: parent.height
        clip: true
    }
    ListView {
        id: strip
        parent: stripViewport
        opacity: Math.max(0, (root.launchCompletion - 0.65) / 0.35)
        visible: opacity > 0
        x: root.scrollOffset
        width: Math.max(parent.width, root.windowCount * 8 + (root.activeIndex >= 0 ? 10 : 0))
        height: parent.height
        orientation: ListView.Horizontal
        interactive: false
        cacheBuffer: Math.max(32, root.windowCount * 8)
        boundsBehavior: Flickable.StopAtBounds
        // Keep ListView at its origin. Scrolling belongs to the outer viewport,
        // so focus-width animations cannot clamp or move the selected range.
        contentX: originX
        model: ScriptModel {
            values: root.windows
        }
        displaced: Transition {
            NumberAnimation {
                property: "x"
                duration: Theme.reducedMotion ? 0 : 220
                easing.type: Easing.OutCubic
            }
        }
        delegate: Item {
            id: dot
            opacity: 0
            scale: 0.5
            Component.onCompleted: appear.start()
            ListView.onRemove: {
                ListView.delayRemove = true;
                appear.stop();
                disappear.start();
            }
            ParallelAnimation {
                id: appear
                NumberAnimation {
                    target: dot
                    property: "opacity"
                    to: 1
                    duration: Theme.reducedMotion ? 0 : 180
                    easing.type: Easing.OutQuad
                }
                NumberAnimation {
                    target: dot
                    property: "scale"
                    to: 1
                    duration: Theme.reducedMotion ? 0 : 240
                    easing.type: Easing.OutBack
                    easing.overshoot: 0.6
                }
            }
            SequentialAnimation {
                id: disappear
                ParallelAnimation {
                    NumberAnimation {
                        target: dot
                        property: "opacity"
                        to: 0
                        duration: Theme.reducedMotion ? 0 : 140
                        easing.type: Easing.InQuad
                    }
                    NumberAnimation {
                        target: dot
                        property: "scale"
                        to: 0.5
                        duration: Theme.reducedMotion ? 0 : 140
                        easing.type: Easing.InCubic
                    }
                }
                PropertyAction {
                    target: dot
                    property: "ListView.delayRemove"
                    value: false
                }
            }
            required property var modelData
            width: root.inFront(modelData) ? 18 : 8
            Behavior on width {
                NumberAnimation {
                    duration: Theme.reducedMotion ? 0 : 220
                    easing.type: Easing.OutCubic
                }
            }
            height: 8
            Rectangle {
                anchors.centerIn: parent
                width: root.inFront(modelData) ? 16 : 6
                height: 6
                radius: 3
                color: root.inFront(modelData) ? Theme.accent : Theme.muted
                Behavior on width {
                    NumberAnimation {
                        duration: Theme.reducedMotion ? 0 : 220
                        easing.type: Easing.OutCubic
                    }
                }
                Behavior on color {
                    ColorAnimation {
                        duration: Theme.reducedMotion ? 0 : 180
                        easing.type: Easing.InOutSine
                    }
                }
            }
        }
    }
    Rectangle {
        x: 0
        y: 3
        width: 2
        height: 2
        radius: 1
        color: Theme.muted
        opacity: !root.launching && root.moreBefore ? 0.5 : 0
        Behavior on opacity {
            NumberAnimation {
                duration: Theme.reducedMotion ? 0 : 140
                easing.type: Easing.InOutSine
            }
        }
    }
    Rectangle {
        x: parent.width - width
        y: 3
        width: 2
        height: 2
        radius: 1
        color: Theme.muted
        opacity: !root.launching && root.moreAfter ? 0.5 : 0
        Behavior on opacity {
            NumberAnimation {
                duration: Theme.reducedMotion ? 0 : 140
                easing.type: Easing.InOutSine
            }
        }
    }
}
