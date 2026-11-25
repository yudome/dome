say "setting up the container"
useradd -m "$USER_NAME"
install -m 4755 "$BIN/rootrun" /usr/local/bin/rootrun
install -m 755 "$BIN/malta" /usr/local/bin/malta
install -d /opt/stubs
cat > /usr/local/bin/m <<EOS
#!/bin/bash
exec runuser -u $USER_NAME -- env TERM=\${TERM:-dumb} HOME=/home/$USER_NAME PATH=/home/$USER_NAME/.local/bin:/opt/stubs:/usr/local/bin:/usr/bin \\
  MALTA_AUR_URL=$AUR_URL MALTA_SUDO=rootrun FLATPAK_STUB_STATE=/home/$USER_NAME/.flatpak-stub NO_COLOR=1 /usr/local/bin/malta "\$@"
EOS
chmod 755 /usr/local/bin/m
install -m 755 "$SRC/bin/fakeroot" /usr/local/bin/fakeroot
install -m 755 "$SRC/bin/flatpak" /opt/stubs/
sed -i 's/^OPTIONS=(.*/OPTIONS=(!strip docs !libtool !staticlibs emptydirs zipman purge !debug !lto)/' /etc/makepkg.conf
echo 'PACMAN_AUTH=(rootrun)' >> /etc/makepkg.conf

build_repo_pkg() {
    local d=/tmp/build/$1
    rm -rf "$d"; mkdir -p /tmp/build; cp -r "$SRC/repo/$1" "$d"
    [ -n "${2:-}" ] && sed -i "s/^pkgver=.*/pkgver=$2/" "$d/PKGBUILD"
    chown -R "$USER_NAME" /tmp/build
    (cd "$d" && runuser -u "$USER_NAME" -- makepkg -fd >/dev/null 2>&1) || { echo "build of $1 failed" >&2; return 1; }
    ls "$d"/*.pkg.tar.zst
}
mkdir -p /srv/repo /srv/debpkg
cp "$(build_repo_pkg libdep-malta)" "$(build_repo_pkg hello-malta)" /srv/repo/
cp "$(build_repo_pkg deb-hello)" /srv/debpkg/
repo-add -q /srv/repo/maltatest.db.tar.gz /srv/repo/*.pkg.tar.zst

sed -i '/^\[core\]/,/^Include/d; /^\[extra\]/,/^Include/d' /etc/pacman.conf
printf '\n[maltatest]\nSigLevel = Optional TrustAll\nServer = file:///srv/repo\n' >> /etc/pacman.conf
if [ -f /bench/bigextra.db.tar.gz ]; then
    mkdir -p /srv/big && cp /bench/bigextra.db.tar.gz /srv/big/ && ln -sf bigextra.db.tar.gz /srv/big/bigextra.db
    printf '\n[bigextra]\nSigLevel = Never\nServer = file:///srv/big\n' >> /etc/pacman.conf
fi
pacman -Sy --noconfirm >/dev/null || { echo "pacman -Sy failed"; exit 1; }
cp "$SRC/bin/TestApp-2.3.1-x86_64.AppImage" /home/$USER_NAME/
mkdeb() {
    local out=$1 f sz; shift
    printf '!<arch>\n' > "$out"
    for f in "$@"; do
        sz=$(stat -c %s "$f")
        printf '%-16s%-12s%-6s%-6s%-8s%-10s`\n' "$(basename "$f")" 0 0 0 100644 "$sz" >> "$out"
        cat "$f" >> "$out"
        [ $((sz % 2)) -eq 1 ] && printf '\n' >> "$out"
    done
}
d=/tmp/debsrc; rm -rf $d; mkdir -p $d/control $d/data/bin $d/data/usr/share/doc/deb-hello
cat > $d/control/control <<'EOC'
Package: deb-hello
Version: 1.0-1
Architecture: amd64
Maintainer: Test <test@example.invalid>
Installed-Size: 4
Depends: libc6 (>= 2.34), libdep-malta (>= 1.0), libweird9
Description: hello from a .deb
 A tiny test package.
EOC
printf '#!/bin/sh\necho postinst ran > /tmp/postinst-ran\n' > $d/control/postinst
printf '#!/bin/sh\necho "$1" > /tmp/postrm-ran\n' > $d/control/postrm
printf '#!/bin/sh\necho deb-hello\n' > $d/data/bin/deb-hello
echo "readme" > $d/data/usr/share/doc/deb-hello/README
chmod 755 $d/data/bin/deb-hello $d/control/postinst $d/control/postrm
echo 2.0 > $d/debian-binary
tar -C $d/control --owner=0 --group=0 -czf $d/control.tar.gz ./control ./postinst ./postrm
tar -C $d/data --owner=0 --group=0 -cJf $d/data.tar.xz .
mkdeb /home/$USER_NAME/hello_1.0_amd64.deb $d/debian-binary $d/control.tar.gz $d/data.tar.xz
chown "$USER_NAME" /home/$USER_NAME/*
cd /home/$USER_NAME
