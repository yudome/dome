import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Wayland

PanelWindow {
    id: root
    anchors { top: true; bottom: true; left: true; right: true }
    color: "transparent"
    exclusionZone: 0
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.namespace: "dome"
    mask: Region { item: widget; Region { item: bubbles } }

    property string state: "closed"
    property real level: 0
    property string status: ""
    property var bubble: null
    readonly property color accent: "#ff55aa"

    Socket {
        id: sock
        path: (Quickshell.env("XDG_RUNTIME_DIR") || "/tmp") + "/dome/agent.sock"
        connected: true
        onConnectionStateChanged: if (connected) { write('{"sub":true}\n'); flush() }
        parser: SplitParser { onRead: line => root.onEvent(JSON.parse(line)) }
    }
    Timer { interval: 2000; repeat: true; running: !sock.connected; onTriggered: sock.connected = true }

    function onEvent(e) {
        switch (e.ev) {
        case "state": state = e.s; if (e.s === "thinking") bubble = null; break
        case "level": level = e.v; break
        case "status": status = e.text; statusFade.restart(); break
        case "confirm": status = e.q + " yes or no"; break
        case "reply":
            if (!bubble) bubble = { text: "", general: !e.bubble }
            bubble.text += e.text
            if (e.bubble) { bubble.x = e.bubble.x; bubble.y = e.bubble.y; bubble.general = false }
            bubble = Object.assign({}, bubble)
            if (e.done) { bubbleFade.interval = bubble.general ? 15000 : 6000; bubbleFade.restart() }
            break
        }
    }

    Item {
        id: widget
        width: 44; height: 44
        visible: root.state !== "closed"
        x: pos.x; y: pos.y
        Rectangle {
            id: blob
            anchors.centerIn: parent
            width: 32; height: 32; radius: 16
            color: root.state === "listening" ? "#7cc4ff" : root.state === "acting" ? root.accent : "#c8b6ff"
            scale: root.state === "listening" ? 1 + root.level * 0.6 : 1
            Behavior on scale { NumberAnimation { duration: 80 } }
            Behavior on color { ColorAnimation { duration: 200 } }
            SequentialAnimation on opacity {
                running: root.state === "idle" || root.state === "acting"; loops: Animation.Infinite
                NumberAnimation { to: 0.55; duration: root.state === "acting" ? 400 : 1600; easing.type: Easing.InOutSine }
                NumberAnimation { to: 1; duration: root.state === "acting" ? 400 : 1600; easing.type: Easing.InOutSine }
            }
            RotationAnimation on rotation { running: root.state === "thinking"; loops: Animation.Infinite; from: 0; to: 360; duration: 900 }
            Rectangle { visible: root.state === "thinking"; width: 8; height: 8; radius: 4; color: "white"; x: 2; y: 12 }
        }
        MouseArea { anchors.fill: parent; drag.target: widget; onReleased: pos.save(widget.x, widget.y) }
    }

    QtObject {
        id: pos
        property real x: root.width / 2 - 22
        property real y: 36
        function save(nx, ny) { x = nx; y = ny; store.setText(JSON.stringify({ x: nx, y: ny })) }
    }
    FileView {
        id: store
        path: (Quickshell.env("XDG_STATE_HOME") || Quickshell.env("HOME") + "/.local/state") + "/dome/widget.json"
        onLoaded: { try { const p = JSON.parse(text()); pos.x = p.x; pos.y = p.y } catch (e) {} }
    }

    Item {
        id: bubbles
        anchors.fill: parent
        Bubble { id: statusLine; text: root.status; x: widget.x + 22 - width / 2; y: widget.y + 50; small: true; visible: text !== "" && widget.visible }
        Bubble {
            visible: root.bubble !== null && root.bubble.text !== ""
            text: root.bubble ? root.bubble.text : ""
            x: root.bubble && !root.bubble.general ? root.bubble.x : widget.x + 22 - width / 2
            y: root.bubble && !root.bubble.general ? root.bubble.y : statusLine.y + statusLine.height + 8
        }
    }
    Timer { id: statusFade; interval: 4000; onTriggered: if (root.state !== "listening") root.status = "" }
    Timer { id: bubbleFade; onTriggered: root.bubble = null }
}
