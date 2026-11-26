pacman -Syu --noconfirm --needed flatpak sudo diffutils >/dev/null 2>&1
install -m755 /d/mt /usr/local/bin/mt
A=com.github.tchx84.Flatseal
for u in b c; do useradd -m $u; done
U() { local u=$1; shift; runuser -u $u -- env -i HOME=/home/$u USER=$u PATH=/usr/local/bin:/usr/bin LANG=en_US.UTF-8 MALTA_FLATPAK_USER=1 MALTA_NO_TUI=1 NO_COLOR=1 "$@"; }
for u in b c; do U $u flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo; U $u flatpak install --user -y --noninteractive flathub $A >/dev/null 2>&1; U $u flatpak uninstall --user -y --noninteractive $A >/dev/null 2>&1; done
t() { local s=$(date +%s%N); "$@" >/tmp/out 2>&1; local c=$?; echo "$(( ($(date +%s%N)-s)/1000000 )) ms exit $c"; }
echo "== dry run"; U b mt -v --dry-run install --flatpak $A; for d in /home/b/.local/share/flatpak/runtime/*/x86_64/*; do echo "$d $(readlink $d/active) $(cat $d/active/deploy 2>/dev/null | strings | grep -m1 "^/")"; done; cat /home/b/.local/share/flatpak/runtime/org.gnome.Platform/x86_64/*/active/metadata; U b flatpak remote-ls --user flathub --runtime --columns=ref,commit 2>/dev/null | grep -E "GL\.default|codecs|gnome.Platform|freedesktop.Platform/"
for i in 1 2 3 4 5; do
  echo "== flatpak"; t U c flatpak install --user -y --noninteractive flathub $A; U c flatpak uninstall --user -y --noninteractive $A >/dev/null 2>&1
  echo "== mt"; t U b mt -v -y install --flatpak $A; tail -3 /tmp/out; U b flatpak uninstall --user -y --noninteractive $A >/dev/null 2>&1
done
U c flatpak install --user -y --noninteractive flathub $A >/dev/null 2>&1
U b mt -y install --flatpak $A >/tmp/out 2>&1; tail -2 /tmp/out
snap() { cd /home/$1/.local/share/flatpak && find app/$A exports -printf '%P\t%y\t%m\t%s\t%l\n' | sed "s/[0-9a-f]\{64\}/C/g" | sort; find app/$A exports -type f ! -name deploy -exec sha256sum {} + | sed "s/[0-9a-f]\{64\}\//C\//g" | sort -k2; cd - >/dev/null; }
snap b > /tmp/sb; snap c > /tmp/sc
echo "== manifest diff (b=mt, c=flatpak)"; diff /tmp/sc /tmp/sb && echo SAME
for u in c b; do echo "== deploy $u"; od -An -c /home/$u/.local/share/flatpak/app/$A/x86_64/stable/active/deploy | tr -s " " | tr -d "\n" | fold -w 200; echo; done
echo "== flatpak sees it"; U b flatpak info --user $A | head -8; U b flatpak list --user --app
U b flatpak run --command=true $A && echo RUNS
U b flatpak update --user -y --noninteractive | tail -2
U b flatpak uninstall --user -y --noninteractive $A | tail -1
