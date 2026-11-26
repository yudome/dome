pacman -Syu --noconfirm --needed flatpak sudo >/dev/null 2>&1
useradd -m b
U="runuser -u b -- env -i HOME=/home/b USER=b PATH=/usr/bin"
$U flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
A=com.github.tchx84.Flatseal
F="flatpak --user -y --noninteractive"
$U flatpak install --user -y flathub $A >/dev/null 2>&1
$U flatpak uninstall --user -y $A >/dev/null 2>&1
t() { local s=$(date +%s%N); "$@" >/dev/null 2>&1; echo "$(( ($(date +%s%N)-s)/1000000 )) ms $*" | sed 's/runuser.*PATH=\/usr\/bin //' | cut -c1-110; }
for i in 1 2 3 4 5; do
  echo "== cold"; t $U $F install flathub $A; t $U $F uninstall $A
  echo "== warm summary"; t $U flatpak remote-info --user flathub $A; ls /home/b/.local/share/flatpak/repo/tmp/cache/summaries | wc -l; t $U $F install flathub $A; t $U $F uninstall $A
  echo "== prefetched"; t $U $F install --no-deploy flathub $A; t $U $F install flathub $A; t $U $F uninstall $A
done
echo "== no-deploy then no"; $U $F install --no-deploy flathub $A >/dev/null 2>&1; $U flatpak list --user --app; du -sh /home/b/.local/share/flatpak/repo/objects; $U flatpak uninstall --user -y --unused >/dev/null 2>&1; $U ostree --repo=/home/b/.local/share/flatpak/repo refs | grep -i flatseal
