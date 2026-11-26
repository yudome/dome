pacman -Syu --noconfirm --needed flatpak sudo strace >/dev/null 2>&1
useradd -m b
U="runuser -u b -- env -i HOME=/home/b USER=b PATH=/usr/bin"
$U flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
A=com.github.tchx84.Flatseal
$U flatpak install --user -y flathub $A >/dev/null 2>&1
$U flatpak uninstall --user -y $A >/dev/null 2>&1
t() { local s=$(date +%s%N); "$@" >/dev/null 2>&1; echo "$(( ($(date +%s%N)-s)/1000000 )) ms $*" | cut -c1-120; }
echo "== gpg fresh homedir"
for i in 1 2 3; do h=$(mktemp -d); t gpg --homedir $h --batch --list-keys; t gpg --homedir $h --batch --import /home/b/.local/share/flatpak/repo/flathub.trustedkeys.gpg; rm -rf $h; done
cat /etc/gnupg/common.conf 2>/dev/null; gpg --version | head -2
echo "== process timeline"
$U strace -f -tt -s 200 -e trace=execve,exit_group -o /tmp/st flatpak install --user -y --noninteractive flathub $A >/dev/null 2>&1
grep -vE 'ENOENT|resumed' /tmp/st | cut -c1-260 | head -80
$U flatpak uninstall --user -y --noninteractive $A >/dev/null 2>&1
echo "== repeat timings"
for i in 1 2 3 4 5; do t $U flatpak install --user -y --noninteractive flathub $A; t $U flatpak uninstall --user -y --noninteractive $A; t $U flatpak install --user -y --noninteractive flathub app/$A/x86_64/stable; t $U flatpak uninstall --user -y --noninteractive $A; done
echo "== summary cache"; ls -la /home/b/.local/share/flatpak/repo/tmp/cache/summaries 2>/dev/null; ls /home/b/.cache/flatpak 2>/dev/null
cat /home/b/.local/share/flatpak/repo/config
