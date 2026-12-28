fails=0
guest() { yudae vm exec "$vm" "export XDG_RUNTIME_DIR=/run/user/\$(id -u); export HYPRLAND_INSTANCE_SIGNATURE=\$(ls -t \$XDG_RUNTIME_DIR/hypr | head -1); export WAYLAND_DISPLAY=\$(ls \$XDG_RUNTIME_DIR | grep -E '^wayland-[0-9]+\$' | head -1); $1"; }
layers() { guest "hyprctl layers" | sed -nE 's/^Monitor (.*):$/M \1/p; s/.*xywh: ([-0-9 ]*),.*namespace: ([^,]*),.*/L \2 \1/p' | awk '$1=="M"{m=$2} $1=="L"{print m, $2, $3, $4, $5, $6}' | grep -E ' (demo|gallery|kit)-'; }
locked() { guest "hyprctl locked" | tr -d ' \n'; }
move() { guest "\$(command -v yudaemond || echo \$HOME/dotfiles/target/bin/daemon/yudaemond) input '[{\"move\":[$1,$2]}]'" >/dev/null; }
do_() { yudae vm "$1" "$vm" "${@:2}" >/dev/null; }
press() { guest "\$(command -v yudaemond || echo \$HOME/dotfiles/target/bin/daemon/yudaemond) input '[{\"move\":[$1,$2]},{\"wait\":60},{\"down\":\"left\"},{\"up\":\"left\"}]'" >/dev/null; }
until_() {
  local name=$1 end=$((SECONDS + 6)); shift
  while ! "$@"; do
    if [ $SECONDS -ge $end ]; then echo "FAIL  $name"; layers | sed 's/^/        /'; fails=$((fails + 1)); return; fi
    sleep 0.1
  done
  echo "ok    $name"
}
seen() { layers | grep -qE "$1"; }
gone() { ! seen "$1"; }
is_locked() { [ "$(locked)" = "$1" ]; }
stays() { sleep 1; "$@"; }
finish() { echo "$fails failed"; exit $((fails > 0)); }
