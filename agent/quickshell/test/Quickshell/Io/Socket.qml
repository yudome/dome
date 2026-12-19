import QtQuick
Item {
    property string path
    property bool connected
    property var parser
    signal connectionStateChanged()
    property var feed: []
    function write(s) { console.log("sent " + s.trim()) }
    function flush() {}
    function push(e) { parser.read(JSON.stringify(e)) }
}
