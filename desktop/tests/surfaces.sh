#!/bin/bash
vm=$1 main=${2:-WAYLAND-1}
. "$(dirname "$0")/guest.sh"

opens_first() { seen "^$main demo-left" || { press 24 16; sleep 0.5; seen "^$main demo-left"; }; }

until_ "a bar on the first screen" seen "^$main demo-bar 0 0 1536 32"
until_ "a bar on the second screen, at another scale" seen "^HEADLESS-2 demo-bar 1536 0 1536 32"
until_ "a note in each corner" seen "^HEADLESS-2 demo-note"
press 24 16
until_ "a popup opens under its item" seen "^$main demo-left -24 8 304"
until_ "a press outside is caught on both screens" seen "^HEADLESS-2 kit-outside"
press 100 110
until_ "a press inside keeps it open" stays seen "demo-left"
press 1510 16
until_ "another item swaps the popup" seen "^$main demo-right 1136 8 424"
until_ "the first one is gone" gone "demo-left"
press 700 500
until_ "a press outside closes it" gone "demo-right|kit-outside"
press 1410 16
until_ "a panel opens in the middle" seen "^$main demo-panel 556 368"
do_ type hello
do_ key esc
until_ "escape closes it" gone "demo-panel|kit-outside"
press 1560 16
until_ "a popup opens on the screen it was pressed on" seen "^HEADLESS-2 demo-left 1512 8 304"
press 1560 16
until_ "pressing its item again closes it" gone "demo-left"
guest "hyprctl output create headless HEADLESS-3" >/dev/null
guest "hyprctl eval 'hl.monitor({ output = \"HEADLESS-3\", mode = \"1920x1200@60\", position = \"3072x0\", scale = \"1.25\" })'" >/dev/null
until_ "a plugged screen can move and scale" seen "^HEADLESS-3 demo-bar 3072 0 1536 32"
until_ "a plugged screen gets its bar" seen "^HEADLESS-3 demo-bar"
until_ "a plugged screen gets its note" seen "^HEADLESS-3 demo-note"
press 3096 16
until_ "a popup opens on the plugged screen" seen "^HEADLESS-3 demo-left"
guest "hyprctl output remove HEADLESS-3" >/dev/null
until_ "an unplugged screen leaves nothing" gone "^HEADLESS-3"
until_ "the others stay" stays seen "^HEADLESS-2 demo-bar"
until_ "a popup still opens elsewhere" opens_first
finish
