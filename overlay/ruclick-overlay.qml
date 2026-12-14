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
    readonly property string socketPath: {
        var runtimeDir = Quickshell.env("XDG_RUNTIME_DIR") || ""
        return runtimeDir.length > 0 ? runtimeDir + "/ruclick/control.sock" : ""
    }

    property string stateText: "standby"
    property string buttonText: "left"
    property string intervalText: "100 ms"
    property string speedText: "10.00/s"
    property string countText: "unlimited"
    property string clicksText: "0"
    property bool connected: false

    function formatInterval(nanoseconds) {
        var ns = Number(nanoseconds)
        if (!isFinite(ns) || ns < 0) return "unknown"

        var value
        var unit
        if (ns >= 1000000000) {
            value = ns / 1000000000
            unit = "s"
        } else if (ns >= 1000000) {
            value = ns / 1000000
            unit = "ms"
        } else if (ns >= 1000) {
            value = ns / 1000
            unit = "µs"
        } else {
            return Math.round(ns) + " ns"
        }

        return Number(value.toFixed(3)).toString() + " " + unit
    }

    function parseStatus(line) {
        var trimmed = line.trim()
        if (trimmed.indexOf("OK ") !== 0) {
            if (trimmed.indexOf("ERR ") === 0) {
                root.stateText = "ERROR"
                root.connected = true
            }
            return
        }

        var fields = {}
        var tokens = trimmed.slice(3).split(/\s+/)
        for (var i = 0; i < tokens.length; i++) {
            var pair = tokens[i].split("=")
            if (pair.length === 2) fields[pair[0]] = pair[1]
        }

        if (!fields.state || !fields.button || !fields.interval_ns) return

        var intervalNs = Number(fields.interval_ns)
        root.stateText = fields.state
        root.buttonText = fields.button
        root.intervalText = root.formatInterval(fields.interval_ns)
        root.speedText = intervalNs > 0
            ? (1000000000 / intervalNs).toFixed(2) + "/s"
            : "0.00/s"
        root.countText = fields.count || "unlimited"
        root.clicksText = fields.clicks || "0"
        root.connected = true
    }

    function requestStatus() {
        if (!statusSocket.connected) return
        statusSocket.write("STATUS\n")
        statusSocket.flush()
    }

    Socket {
        id: statusSocket
        path: root.socketPath
        connected: false

        parser: SplitParser {
            splitMarker: "\n"
            onRead: function(data) {
                root.parseStatus(data)
            }
        }

        onConnectedChanged: {
            root.connected = connected
            if (connected) root.requestStatus()
        }

        onError: function(error) {
            root.connected = false
            connected = false
        }
    }

    Timer {
        interval: 250
        running: root.connected
        repeat: true
        onTriggered: root.requestStatus()
    }

    Timer {
        interval: 1000
        running: !root.connected && root.socketPath.length > 0
        repeat: true
        triggeredOnStart: true
        onTriggered: {
            if (!statusSocket.connected) statusSocket.connected = true
        }
    }

    Component.onCompleted: {
        if (socketPath.length > 0) statusSocket.connected = true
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
