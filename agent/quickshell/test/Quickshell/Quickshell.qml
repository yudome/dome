pragma Singleton
import QtQuick
QtObject { function env(n) { return n === "HOME" ? "/tmp/home" : "" } }
