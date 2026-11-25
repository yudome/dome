#!/bin/bash
set -uo pipefail
SRC=/src/tests/arch
BIN=/out
AUR_URL=$MALTA_AUR_URL
USER_NAME=gabe
PASS=0
FAIL=0
say() { printf '\n\033[1m== %s\033[0m\n' "$*"; }
ok() { PASS=$((PASS + 1)); printf '  \033[32mok\033[0m   %s\n' "$*"; }
bad() { FAIL=$((FAIL + 1)); printf '  \033[31mFAIL\033[0m %s\n' "$*"; }
check() { local d=$1; shift; if "$@" >/dev/null 2>&1; then ok "$d"; else bad "$d"; fi; }
source "$SRC/setup.sh" >/dev/null 2>&1

say "stand-ins for Obsidian's Arch dependencies"
mkdir -p /tmp/stand && chown $USER_NAME /tmp/stand
for p in gtk3 libnotify nss libxss libxtst xdg-utils at-spi2-core libsecret; do
    mkdir -p /tmp/stand/$p
    printf 'pkgname=%s\npkgver=1\npkgrel=1\narch=(any)\npackage() { :; }\n' $p > /tmp/stand/$p/PKGBUILD
    chown -R $USER_NAME /tmp/stand/$p
    (cd /tmp/stand/$p && runuser -u $USER_NAME -- makepkg -fd >/dev/null 2>&1) && cp /tmp/stand/$p/*.pkg.tar.zst /srv/repo/
done
repo-add -q /srv/repo/maltatest.db.tar.gz /srv/repo/*.pkg.tar.zst
pacman -Sy >/dev/null
cp /debs/*.deb /home/$USER_NAME/ && chown $USER_NAME /home/$USER_NAME/*.deb

say "command-line tools (no dependencies)"
for t in ripgrep:rg bat:bat fd:fd; do
    pkg=${t%%:*}; cmd=${t##*:}
    m -y install --local ./$pkg.deb >/tmp/$pkg.log 2>&1
    check "$pkg installed"                pacman -Q $pkg
    check "$cmd runs"                     bash -c "$cmd --version"
    check "$pkg man page packaged"        bash -c "pacman -Ql $pkg | grep -q /usr/share/man/"
done
check "list --source deb shows all three" bash -c 'test $(m list --source deb | grep -cE "^(ripgrep|bat|fd) ") -eq 3'

say "Obsidian (Electron app, deps and install scripts)"
time m -y install --local ./obsidian.deb >/tmp/obs.log 2>&1
grep -v "^installing" /tmp/obs.log | tail -8
check "pacman had no warnings"           bash -c '! grep -qi "^warning" /tmp/obs.log /tmp/ripgrep.log /tmp/bat.log /tmp/fd.log'
check "obsidian installed"                pacman -Q obsidian
check "files under /opt/Obsidian"         test -x /opt/Obsidian/obsidian
for d in gtk3 libnotify nss libxss libxtst xdg-utils at-spi2-core util-linux-libs libsecret; do
    check "dependency $d"                 bash -c "pacman -Qi obsidian | sed -n '/^Depends On/,/^Optional/p' | grep -qw $d"
done
check "no unmatched dependencies"         bash -c '! grep -q "no Arch match" /tmp/obs.log'
check "postinst put obsidian on PATH"     bash -c '[ "$(readlink /usr/bin/obsidian)" = /opt/Obsidian/obsidian ]'
check "postinst made the sandbox setuid"  bash -c '[ "$(stat -c %a /opt/Obsidian/chrome-sandbox)" = 4755 ]'
m -y remove obsidian ripgrep bat fd >/tmp/rm.log 2>&1
check "obsidian removed"                  bash -c '! pacman -Q obsidian'
check "postrm removed the PATH link"      bash -c '! test -e /usr/bin/obsidian'
check "tools removed"                     bash -c '! pacman -Q ripgrep && ! pacman -Q bat && ! pacman -Q fd'

printf '\n\033[1m%d passed, %d failed\033[0m\n' $PASS $FAIL
[ $FAIL -eq 0 ]
