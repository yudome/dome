#!/bin/bash
vm=$1 picture=$2
. "$(dirname "$0")/guest.sh"

quiet() { [ -z "$(guest "cat /tmp/s.log")" ]; }

until_ "starts unlocked" is_locked false
press 1457 16
until_ "the lock button locks" is_locked true
sleep 1.5
[ -n "$picture" ] && yudae vm screenshot "$vm" "$picture" >/dev/null
do_ type wrong
do_ key ret
until_ "a wrong word keeps it locked" stays is_locked true
guest "hyprctl output create headless HEADLESS-3" >/dev/null
until_ "a screen plugged in while locked stays locked" stays is_locked true
guest "hyprctl output remove HEADLESS-3" >/dev/null
guest "hyprctl eval 'hl.monitor({ output = \"HEADLESS-2\", mode = \"1920x1200@60\", position = \"1536x0\", scale = \"1\" })'" >/dev/null
until_ "a new scale while locked stays locked" stays is_locked true
[ -n "$picture" ] && yudae vm screenshot "$vm" "${picture%.png}-scaled.png" >/dev/null
for _ in 1 2 3 4 5; do do_ key backspace; done
do_ key esc
press 200 700
until_ "escape and a click beside the field keep it locked" stays is_locked true
do_ type open
do_ key ret
until_ "the right word unlocks" is_locked false
press 1457 16
until_ "it locks a second time" is_locked true
until_ "nothing went wrong on the way" quiet
guest "pkill -9 -x surfaces"
until_ "a crash leaves it locked" stays is_locked true
finish
