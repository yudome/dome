import QtQuick
QtObject { property string path; property var lines: []; signal loaded(); function text() { return "" } function setText(t) { console.log("saved " + t) } }
