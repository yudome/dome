#!/bin/bash
vm=$1 main=${2:-WAYLAND-1} pictures=$3
. "$(dirname "$0")/guest.sh"

take() { [ -z "$pictures" ] || { sleep 0.4; yudae vm screenshot "$vm" "$pictures/$1.png" >/dev/null; }; }
box() { layers | sed -nE "s/^$main $1 (.*)/\1/p"; }
beside() {
  local bar popup
  read -r -a bar <<< "$(box "$1")"; read -r -a popup <<< "$(box "$2")"
  [ ${#popup[@]} = 4 ] || return 1
  case $3 in
    above) [ $((popup[1] + popup[3])) -le $((bar[1] + 40)) ] && [ "${popup[1]}" -lt "${bar[1]}" ] ;;
    after) [ "${popup[0]}" -lt $((bar[0] + bar[2] + 10)) ] && [ $((popup[0] + popup[2])) -gt $((bar[0] + bar[2] + 100)) ] ;;
    before) [ "${popup[0]}" -lt $((bar[0] - 100)) ] && [ $((popup[0] + popup[2])) -le $((bar[0] + 40)) ] ;;
  esac
}

until_ "a bar at the bottom" seen "^$main demo-bottom [0-9]+ 832 [0-9]+ 32"
until_ "a bar on the left" seen "^$main demo-side 0 "
until_ "a bar on the right" seen "^$main demo-far 1[0-9]+ "
until_ "all of them on the second screen" seen "^HEADLESS-2 demo-far"
press 1520 848
until_ "a popup opens above a bottom bar" beside demo-bottom demo-above above
take above
press 16 16
until_ "a popup opens beside a left bar" beside demo-side demo-beside after
take beside
press 1520 816
until_ "a popup opens beside a right bar" beside demo-far demo-before before
take before
press 16 848
until_ "a full overlay covers the screen" seen "^$main demo-full 0 0 1536 864"
take full
do_ key esc
until_ "escape closes it" gone "demo-full|kit-outside"
finish
