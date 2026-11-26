pacman -Syu --noconfirm --needed flatpak sudo >/dev/null 2>&1
useradd -m b
U="runuser -u b -- env -i HOME=/home/b USER=b PATH=/usr/bin"
$U flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
A=com.github.tchx84.Flatseal
$U flatpak install --user -y flathub $A >/dev/null 2>&1
$U flatpak uninstall --user -y $A >/dev/null 2>&1
echo "== tree after"; find /home/b/.local/share/flatpak/repo/tmp /home/b/.cache -maxdepth 4 2>/dev/null | head -30
echo "== verbose"
$U flatpak -v --ostree-verbose --user install -y --noninteractive flathub $A 2>&1 | awk '{ print strftime("%T") " " $0; fflush() }' | cut -c1-230 | grep -v '^\s*$' | head -250
echo "== tree after 2"; find /home/b/.local/share/flatpak/repo/tmp /home/b/.cache -maxdepth 4 -exec ls -ld {} + 2>/dev/null | head -30
