import QtQuick
import QtQuick.Layouts
import Quickshell

// A gallery of the shared shell states for a human to look at, run under a
// compositor: tests/qml/run.sh ShellStatesTest.qml. It draws StateMessage,
// ShellDialogCard, ControlSwitch, ActionButton tones and the period picker,
// and prints SHELL_STATES_DONE.
ShellRoot {
    FloatingWindow {
        implicitWidth: 1280
        implicitHeight: 800
        color: "#26262a"
        Flow {
            anchors.fill: parent
            anchors.margins: 12
            spacing: 12
            Repeater {
                model: 1
                Item {
                    width: 0
                    height: 0
                }
            }
            Rectangle {
                width: 300
                height: 560
                radius: 16
                color: Theme.popupSurface
                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 8
                    spacing: 4
                    StateMessage {
                        compact: true
                        iconName: "network-offline-symbolic"
                        title: "No active network connection"
                    }
                    StateMessage {
                        compact: true
                        loading: true
                        title: "Looking for networks…"
                    }
                    StateMessage {
                        compact: true
                        tone: "danger"
                        title: "Could not load connections"
                        detail: "Open Network settings to manage them."
                        actionText: "Try again"
                    }
                    StateMessage {
                        compact: true
                        tone: "warning"
                        title: "Some search sources are unavailable"
                    }
                    StateMessage {
                        compact: true
                        tone: "success"
                        title: "Restarted foo.service"
                    }
                    StateMessage {
                        fill: true
                        iconName: "checkbox-checked-symbolic"
                        title: "No tasks"
                        detail: "Add one above to start your list."
                    }
                }
            }
            Rectangle {
                width: 340
                height: 560
                radius: 16
                color: Theme.popupSurface
                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 12
                    spacing: 8
                    Row {
                        spacing: 12
                        ControlSwitch {
                            checked: false
                        }
                        ControlSwitch {
                            checked: true
                        }
                        ControlSwitch {
                            checked: false
                            enabled: false
                        }
                    }
                    Row {
                        spacing: 8
                        ActionButton {
                            text: "Wait"
                        }
                        ActionButton {
                            text: "Allow"
                            tone: "primary"
                        }
                        ActionButton {
                            text: "Force Quit"
                            tone: "danger"
                        }
                    }
                    ControlRow {
                        Layout.fillWidth: true
                        title: "Shut Down"
                        iconName: "system-shutdown-symbolic"
                        destructive: true
                    }
                    ControlRow {
                        Layout.fillWidth: true
                        title: "Cancel"
                        iconName: "window-close-symbolic"
                    }
                }
            }
            ShellDialogCard {
                width: 420
                tone: "danger"
                title: "“Notes” is not responding"
                body: "You can wait for it to respond, or force it to quit. Unsaved work in this application is lost."
                secondaryText: "Wait"
                primaryText: "Force Quit"
            }
            Rectangle {
                width: 380
                height: 330
                radius: 16
                color: Theme.popupSurface
                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 10
                    spacing: 8
                    CalendarPeriodPicker {
                        Layout.fillWidth: true
                        Layout.preferredHeight: 110
                        level: 2
                        year: 2024
                        selectedDate: new Date(2024, 5, 1)
                    }
                }
            }
        }
        Timer {
            interval: 6000
            running: true
            onTriggered: console.warn("SHELL_STATES_DONE")
        }
    }
}
