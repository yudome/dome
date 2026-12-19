import QtQuick
import QtQuick.Window
import "dome"
Window {
    id: win
    width: 1920; height: 1080; visible: true; color: "#303446"
    Rectangle { x: 100; y: 500; width: 80; height: 30; radius: 6; color: "#8caaee"; Text { anchors.centerIn: parent; text: "Save" } }
    Text { x: 920; y: 8; text: "12:03"; color: "white"; font.pixelSize: 18 }
    DomeOverlay { id: o }
    property var sock: o.children.length ? null : null
    function find(item, name) { for (let i = 0; i < item.data.length; i++) { const c = item.data[i]; if (c && c.toString().indexOf(name) === 0) return c } return null }
    property int step: 0
    Timer {
        interval: 120; repeat: true; running: true
        onTriggered: {
            const s = find(o, "Socket")
            const ev = [
                {ev: "state", s: "listening"}, {ev: "level", v: 0.7},
                {ev: "state", s: "thinking"}, {ev: "status", text: "click 1 Save · Thunar"}, {ev: "state", s: "acting"},
                {ev: "reply", text: "Saved the file ", done: false, at: {x: 100, y: 500, w: 80, h: 30}, bubble: {x: 192, y: 485, side: "right"}},
                {ev: "reply", text: "as report.pdf.", done: true, at: {x: 100, y: 500, w: 80, h: 30}, bubble: {x: 192, y: 485, side: "right"}},
                {ev: "state", s: "idle"}
            ]
            if (step < ev.length) { s.push(ev[step]); step++; return }
            if (step === ev.length) { step++; win.contentItem.grabToImage(r => { r.saveToFile("./targeted.png"); next() }) }
        }
    }
    function next() {
        const s = find(o, "Socket")
        s.push({ev: "state", s: "thinking"})
        s.push({ev: "status", text: "find *.png"})
        s.push({ev: "reply", text: "Your newest screenshot is open.", done: true})
        s.push({ev: "state", s: "idle"})
        console.log("bubble general=" + o.bubble.general + " text=" + o.bubble.text + " state=" + o.state + " status=" + o.status)
        g.start()
    }
    Timer { id: g; interval: 400; onTriggered: win.contentItem.grabToImage(r => { r.saveToFile("./general.png"); Qt.quit() }) }
}
