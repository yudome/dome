#!/bin/sh
set -e
cd "$(dirname "$0")"
mkdir -p dome
sed -e '/WlrLayershell\./d' -e '/exclusionMode:/d' -e '/^    anchors { top: true/d' ../dome/DomeOverlay.qml > dome/DomeOverlay.qml
cp ../dome/Bubble.qml dome/
QT_QPA_PLATFORM=offscreen qml6 -I . main.qml 2>/dev/null || QT_QPA_PLATFORM=offscreen /usr/lib/qt6/bin/qml -I . main.qml
ls targeted.png general.png
