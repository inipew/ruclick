import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import Quickshell.Wayland

ShellRoot {
    id: root

    readonly property real cardOpacity: {
        var raw = parseFloat(Quickshell.env("RUCLICK_OPACITY") || "0.85")
        if (isNaN(raw)) return 0.85
        return Math.max(0.1, Math.min(1.0, raw))
    }
    readonly property string ruclickBin: Quickshell.env("RUCLICK_BIN") || "ruclick"

    property string stateText: "standby"
    property string buttonText: "left"
    property string intervalText: "100ms"
    property string speedText: "10.00/s"
    property string countText: "unlimited"
    property string clicksText: "0"
    property bool connected: false

    function parseStatus(output) {
        var lines = output.trim().split("\n")
        for (var i = 0; i < lines.length; i++) {
            var line = lines[i].trim()
            var idx = line.indexOf(":")
            if (idx < 0) continue
            var key = line.slice(0, idx).trim()
            var val = line.slice(idx + 1).trim()
            if (key === "state") root.stateText = val
            else if (key === "button") root.buttonText = val
            else if (key === "interval") root.intervalText = val
            else if (key === "speed") root.speedText = val.replace(" clicks/s (theoretical)", "/s")
            else if (key === "count") root.countText = val
            else if (key === "clicks") root.clicksText = val
        }
        root.connected = true
    }

    Process {
        id: statusProc
        command: [root.ruclickBin, "control", "status"]
        stdout: StdioCollector {
            onStreamFinished: {
                if (this.text && this.text.trim().length > 0) {
                    root.parseStatus(this.text)
                }
            }
        }
        onExited: function(exitCode, exitStatus) {
            if (exitCode !== 0) {
                root.connected = false
            }
        }
    }

    Timer {
        interval: 120
        running: true
        repeat: true
        triggeredOnStart: true
        onTriggered: {
            if (!statusProc.running) {
                statusProc.running = true
            }
        }
    }

    PanelWindow {
        id: overlayWindow

        anchors {
            top: true
            right: true
        }
        margins {
            top: 16
            right: 16
        }

        exclusiveZone: 0
        WlrLayershell.layer: WlrLayer.Overlay
        WlrLayershell.namespace: "ruclick:overlay"
        color: "transparent"

        // Empty mask makes the entire overlay click-through.
        mask: Region {}

        implicitWidth: card.implicitWidth + 4
        implicitHeight: card.implicitHeight + 4

        Rectangle {
            id: card
            anchors.centerIn: parent
            radius: 10
            color: Qt.rgba(0.08, 0.09, 0.12, root.cardOpacity)
            border.width: 1
            border.color: root.stateText === "running"
                ? Qt.rgba(0.40, 0.89, 0.61, Math.min(1.0, root.cardOpacity + 0.1))
                : Qt.rgba(0.75, 0.78, 0.85, Math.min(0.45, root.cardOpacity * 0.45))

            implicitWidth: layout.implicitWidth + 24
            implicitHeight: layout.implicitHeight + 18

            ColumnLayout {
                id: layout
                anchors.centerIn: parent
                spacing: 6

                RowLayout {
                    spacing: 8
                    Layout.fillWidth: true

                    Rectangle {
                        width: 9
                        height: 9
                        radius: 5
                        color: !root.connected
                            ? "#eb6f92"
                            : (root.stateText === "running" ? "#66e39b" : "#f6c177")
                    }

                    Text {
                        text: "ruclick"
                        color: "#e6edf3"
                        font.pixelSize: 13
                        font.bold: true
                        font.family: "monospace"
                    }

                    Item { Layout.fillWidth: true }

                    Text {
                        text: root.connected ? root.stateText.toUpperCase() : "CONNECTING"
                        color: !root.connected
                            ? "#eb6f92"
                            : (root.stateText === "running" ? "#66e39b" : "#f6c177")
                        font.pixelSize: 12
                        font.bold: true
                        font.family: "monospace"
                    }
                }

                GridLayout {
                    columns: 2
                    columnSpacing: 14
                    rowSpacing: 3

                    Text {
                        text: "Button"
                        color: "#8b949e"
                        font.pixelSize: 11
                        font.family: "monospace"
                    }
                    Text {
                        text: root.buttonText
                        color: "#e6edf3"
                        font.pixelSize: 11
                        font.family: "monospace"
                        horizontalAlignment: Text.AlignRight
                        Layout.fillWidth: true
                    }

                    Text {
                        text: "Interval / Speed"
                        color: "#8b949e"
                        font.pixelSize: 11
                        font.family: "monospace"
                    }
                    Text {
                        text: root.intervalText + " (" + root.speedText + ")"
                        color: "#e6edf3"
                        font.pixelSize: 11
                        font.family: "monospace"
                        horizontalAlignment: Text.AlignRight
                        Layout.fillWidth: true
                    }

                    Text {
                        text: "Clicks"
                        color: "#8b949e"
                        font.pixelSize: 11
                        font.family: "monospace"
                    }
                    Text {
                        text: root.countText === "unlimited"
                            ? root.clicksText
                            : (root.clicksText + " / " + root.countText)
                        color: "#e6edf3"
                        font.pixelSize: 11
                        font.family: "monospace"
                        horizontalAlignment: Text.AlignRight
                        Layout.fillWidth: true
                    }
                }

                Text {
                    text: "ALT+F6 Start  F7 Stop  F8/F9 Speed"
                    color: "#7d8590"
                    font.pixelSize: 10
                    font.family: "monospace"
                }
            }
        }
    }
}
