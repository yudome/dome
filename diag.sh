set -x
pacman -Syu --noconfirm --needed flatpak sudo strace >/dev/null 2>&1
useradd -m b
U="runuser -u b -- env -i HOME=/home/b USER=b PATH=/usr/bin"
$U flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
$U flatpak update --user --appstream >/dev/null 2>&1
A=com.github.tchx84.Flatseal
$U flatpak install --user -y flathub $A >/dev/null 2>&1
$U flatpak uninstall --user -y $A >/dev/null 2>&1
t() { local s=$(date +%s%N); "$@" >/dev/null 2>&1; echo "$(( ($(date +%s%N)-s)/1000000 )) ms"; }
for i in 1 2 3; do
  echo "== plain"; t $U flatpak install --user -y --noninteractive flathub $A; t $U flatpak uninstall --user -y --noninteractive $A
  echo "== fullref"; t $U flatpak install --user -y --noninteractive flathub app/$A/x86_64/stable; t $U flatpak uninstall --user -y --noninteractive $A
  echo "== notriggers"; t $U FLATPAK_TRIGGERSDIR=/nonexistent flatpak install --user -y --noninteractive flathub $A; t $U flatpak uninstall --user -y --noninteractive $A
  echo "== norelated"; t $U flatpak install --user -y --noninteractive --no-related flathub $A; t $U flatpak uninstall --user -y --noninteractive $A
  echo "== nodeltas"; t $U flatpak install --user -y --noninteractive --no-static-deltas flathub $A; t $U flatpak uninstall --user -y --noninteractive $A
  echo "== uninstall keeps objects? then reinstall"; t $U flatpak install --user -y --noninteractive flathub $A; $U flatpak uninstall --user -y --noninteractive --keep-ref $A >/dev/null 2>&1; t $U flatpak install --user -y --noninteractive flathub $A; t $U flatpak uninstall --user -y --noninteractive $A
done
echo "== version"; t $U flatpak --version
echo "== verbose run"
$U flatpak -v --user install -y --noninteractive flathub $A 2>&1 | grep -E '^F: [0-9]' | head -150
$U flatpak uninstall --user -y --noninteractive $A >/dev/null 2>&1
echo "== strace"
$U strace -f -c -o /tmp/st flatpak install --user -y --noninteractive flathub $A >/dev/null 2>&1; head -30 /tmp/st
$U flatpak uninstall --user -y --noninteractive $A >/dev/null 2>&1
$U strace -f -tt -e trace=execve,connect -o /tmp/st2 flatpak install --user -y --noninteractive flathub $A >/dev/null 2>&1; grep -E 'execve|connect' /tmp/st2 | grep -v ENOENT | head -60
$U flatpak info --user $A | head -20
