import QtQuick

Rectangle {
    property alias text: label.text
    property bool small: false
    width: Math.min(360, label.implicitWidth + 24)
    height: label.implicitHeight + (small ? 10 : 16)
    radius: 12
    color: "#e61e1e2e"
    border.color: "#33ffffff"
    opacity: visible ? 1 : 0
    Behavior on opacity { NumberAnimation { duration: 150 } }
    Text {
        id: label
        anchors.centerIn: parent
        width: Math.min(implicitWidth, 336)
        wrapMode: Text.Wrap
        color: "#cdd6f4"
        font.pixelSize: parent.small ? 12 : 14
    }
}
