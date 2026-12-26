#!/bin/bash
vm=$1 main=${2:-WAYLAND-1} pictures=$3
. "$(dirname "$0")/guest.sh"

take() { [ -z "$pictures" ] || { sleep 0.5; guest "grim -o $main /tmp/$1.png" >/dev/null; yudae vm pull "$vm" "/tmp/$1.png" "$pictures/$1.png" >/dev/null; }; }

until_ "the controls open by themselves" seen "^$main gallery-controls"
move 700 800
until_ "no tip without a pointer on an item" stays gone "kit-tip"
move 40 16
until_ "a tip shows below the bar" seen "^$main kit-tip 4 32"
until_ "it stays" stays seen "kit-tip"
move 176 16
until_ "it follows to the next item" seen "^$main kit-tip [5-9][0-9]+ 32|^$main kit-tip 1[0-9][0-9] 32"
move 700 800
until_ "it leaves with the pointer" gone "kit-tip"
move 1576 16
until_ "a tip shows on the second screen" seen "^HEADLESS-2 kit-tip 15[0-9]+ 32"
move 110 16
until_ "a tip shows for lists" seen "^$main kit-tip"
press 110 16
until_ "a press puts the tip away and opens the lists" seen "^$main gallery-lists"
until_ "the tip is gone" stays gone "kit-tip"
do_ type lagoon
do_ key down
do_ key down
do_ key enter
take lists
press 176 16
until_ "the scenes open" seen "^$main gallery-scenes"
move 700 840
take scenes
do_ key esc
until_ "escape closes them" gone "gallery-scenes"
finish
