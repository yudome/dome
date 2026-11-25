#!/bin/bash
set -uo pipefail

SRC=/src/tests/arch
BIN=/out
AUR_URL=${MALTA_AUR_URL:?}
USER_NAME=gabe
PASS=0
FAIL=0

say() { printf '\n\033[1m== %s\033[0m\n' "$*"; }
ok() { PASS=$((PASS + 1)); printf '  \033[32mok\033[0m   %s\n' "$*"; }
bad() { FAIL=$((FAIL + 1)); printf '  \033[31mFAIL\033[0m %s\n' "$*"; }
check() { local d=$1; shift; if "$@" >/dev/null 2>&1; then ok "$d"; else bad "$d"; fi; }

source "$SRC/setup.sh"

say "basics"
check "version prints"                     bash -c 'm --version | grep -q "^malta "'
check "help lists install"                 bash -c 'm help | grep -q "malta install"'
check "unknown command exits 2"            bash -c 'm frobnicate; [ $? -eq 2 ]'
check "unknown command suggests install"   bash -c 'm firefoxx 2>&1 | grep -q "malta install firefoxx"'

say "search and info"
out=$(m search hello 2>&1)
check "search finds the repo package"      grep -q "maltatest/hello-malta 1.0-1" <<<"$out"
out=$(m search malta-aur 2>&1)
check "search finds AUR packages"          grep -q "aur/malta-aur-lib 1.0-1" <<<"$out"
check "AUR results sorted by popularity"   bash -c "grep -n '^aur/' <<<'$out' | head -1 | grep -q malta-aur-lib"
out=$(m search gimp 2>&1)
check "search finds Flatpak apps"          grep -q "flatpak/org.gimp.GIMP" <<<"$out"
check "search for nothing exits 1"         bash -c 'm search zzzznothinghere --no-aur --no-flatpak; [ $? -eq 1 ]'
out=$(m info hello-malta 2>&1)
check "info shows repo source"             grep -q "repo (maltatest)" <<<"$out"
check "info shows provides"                grep -q "hello-virtual" <<<"$out"
out=$(m info malta-aur-prov 2>&1)
check "info for AUR shows orphaned"        grep -q "orphaned" <<<"$out"

say "dry run changes nothing"
out=$(m --dry-run install hello-malta 2>&1)
check "dry run shows the pacman command"   grep -q "rootrun pacman -S --needed --noconfirm hello-malta" <<<"$out"
check "dry run installed nothing"          bash -c '! pacman -Q hello-malta'

say "install from the repo"
m -y install hello-malta >/tmp/log 2>&1
check "hello-malta installed"              pacman -Q hello-malta
check "its dependency came along"          pacman -Q libdep-malta
check "dependency marked as dependency"    bash -c 'pacman -Qi libdep-malta | grep -q "Installed as a dependency"'
check "hello-malta runs"                bash -c 'hello-malta | grep -q "v1.0"'
out=$(m list 2>&1)
check "list shows it, tagged maltatest"    grep -Eq "^hello-malta +1.0-1 +maltatest" <<<"$out"
check "list hides dependencies"            bash -c "! grep -q '^libdep-malta' <<<'$out'"
check "list --all shows dependencies"      bash -c 'm list --all | grep -q "^libdep-malta"'
check "install by provides name works"     bash -c 'm -y --dry-run install hello-virtual 2>&1 | grep -q "pacman -S --needed --noconfirm hello-virtual"'

say "install from the AUR (with AUR deps and a provides)"
m -y install malta-aur-app >/tmp/aur.log 2>&1
check "malta-aur-app installed"            pacman -Q malta-aur-app
check "AUR dep malta-aur-lib installed"    pacman -Q malta-aur-lib
check "libthing came from malta-aur-prov"  pacman -Q malta-aur-prov
check "app is explicit"                    bash -c 'pacman -Qi malta-aur-app | grep -q "Explicitly installed"'
check "AUR deps are dependencies"          bash -c 'pacman -Qi malta-aur-lib | grep -q "Installed as a dependency"'
check "deps built before the app"          bash -c "grep -n 'building' /tmp/aur.log | tail -1 | grep -q malta-aur-app"
check "app runs"                           bash -c 'malta-aur-app | grep -q "aur app 1.0"'
check "list --source aur shows the app"    bash -c 'm list --source aur | grep -q "^malta-aur-app"'
m -y install malta-aur-lib >/tmp/aur2.log 2>&1
check "second install reuses the build"    grep -q "already built" /tmp/aur2.log
check "AUR typo explains and suggests"     bash -c 'm -y install hello-maltaa 2>&1 | grep -q "isn.t in the repos or the AUR"'
check "root can't build AUR packages"      bash -c 'MALTA_AUR_URL='"$AUR_URL"' HOME=/root /usr/local/bin/malta -y install --aur malta-aur-prov 2>&1 | grep -q "as root"'

say "install local files"
m -y install ./TestApp-2.3.1-x86_64.AppImage >/tmp/app.log 2>&1
check "AppImage copied"                    test -x /home/$USER_NAME/.local/share/malta/appimages/testapp.AppImage
check "AppImage linked on PATH"            test -L /home/$USER_NAME/.local/bin/testapp
check "AppImage runs by name"              bash -c 'runuser -u gabe -- /home/gabe/.local/bin/testapp | grep -q "testapp running"'
check "desktop entry uses embedded name"   grep -q "^Name=Test App$" /home/$USER_NAME/.local/share/applications/malta-testapp.desktop
check "desktop entry uses embedded icon"   grep -q "^Icon=/home/$USER_NAME/.local/share/malta/icons/testapp.png$" /home/$USER_NAME/.local/share/applications/malta-testapp.desktop
m -y install --local ./hello_1.0_amd64.deb >/tmp/deb.log 2>&1
check ".deb converted and installed"       pacman -Q deb-hello
check "list --source deb shows it"         bash -c 'm list --source deb | grep -q "^deb-hello"'
check ".deb binary moved to /usr/bin"      bash -c 'deb-hello | grep -q deb-hello && pacman -Qo /usr/bin/deb-hello'
check ".deb docs kept in the package"      bash -c 'pacman -Ql deb-hello | grep -q /usr/share/doc/deb-hello/README'
check ".deb deps mapped (libdep-malta)"    bash -c 'pacman -Qi deb-hello | grep -E "^Depends On" | grep -q libdep-malta'
check ".deb libc6 mapped to glibc"         bash -c 'pacman -Qi deb-hello | grep -E "^Depends On" | grep -q glibc'
check "unmatched .deb dep is warned"       grep -q "libweird9" /tmp/deb.log
check ".deb postinst ran on install"      bash -c 'grep -q "postinst ran" /tmp/postinst-ran && grep -q "install scripts" /tmp/deb.log'
pkgfile=$(ls /srv/debpkg/*.pkg.tar.zst)
cp "$pkgfile" /home/$USER_NAME/ && chown $USER_NAME /home/$USER_NAME/*.pkg.tar.zst
m -y remove deb-hello >/dev/null 2>&1
check ".deb postrm ran on remove"         grep -qx remove /tmp/postrm-ran
m -y install "./$(basename "$pkgfile")" >/tmp/pkg.log 2>&1
check "pacman package file installed"      pacman -Q deb-hello
check "recorded as a pkg file"             bash -c 'm list --source pkg | grep -q "^deb-hello"'
check "not-a-package file is refused"      bash -c 'echo hi > /tmp/x.txt; m -y install --local /tmp/x.txt 2>&1 | grep -q "not a .deb"'

say "install from Flathub"
m -y install org.gimp.GIMP >/tmp/fp.log 2>&1
check "flatpak install called with remote" grep -q "flatpak install -y --noninteractive flathub org.gimp.GIMP" /home/$USER_NAME/.flatpak-stub/log
check "list shows the Flatpak app"         bash -c 'm list --source flatpak | grep -q "^org.gimp.GIMP"'
check "list shows every source at once"    bash -c 'out=$(m list); for s in maltatest aur appimage pkg flatpak; do grep -q " $s$" <<<"$out" || exit 1; done'

say "updates across sources"
check "nothing to update at first"         bash -c 'm update --check 2>&1 | grep -q "up to date"'
cp "$(build_repo_pkg hello-malta 1.1)" /srv/repo/ && repo-add -q /srv/repo/maltatest.db.tar.gz /srv/repo/hello-malta-1.1-1-any.pkg.tar.zst
pacman -Sy >/dev/null 2>&1
curl -fsS "$AUR_URL/_set?name=malta-aur-lib&version=1.1-1" >/dev/null
out=$(m update --check 2>&1)
check "check sees the repo update"         grep -q "hello-malta 1.0-1 -> 1.1-1" <<<"$out"
check "check sees the AUR update"          grep -q "malta-aur-lib 1.0-1 -> 1.1-1" <<<"$out"
m -y update >/tmp/up.log 2>&1
check "repo package updated"               bash -c 'pacman -Q hello-malta | grep -q 1.1-1'
check "AUR package rebuilt and updated"    bash -c 'pacman -Q malta-aur-lib | grep -q 1.1-1'
check "update kept it a dependency"        bash -c 'pacman -Qi malta-aur-lib | grep -q "Installed as a dependency"'
check "flatpak update ran"                 grep -q "flatpak update -y" /home/$USER_NAME/.flatpak-stub/log
check "all up to date afterwards"          bash -c 'm update --check 2>&1 | grep -q "up to date"'

say "remove from every source"
check "removing something absent explains" bash -c 'm -y remove not-installed-thing 2>&1 | grep -q "isn.t installed"'
m -y remove testapp org.gimp.GIMP malta-aur-app deb-hello hello-malta >/tmp/rm.log 2>&1
check "AppImage files gone"                bash -c '! test -e /home/gabe/.local/bin/testapp && ! test -e /home/gabe/.local/share/applications/malta-testapp.desktop'
check "Flatpak removed"                    bash -c '! grep -q gimp /home/gabe/.flatpak-stub/apps'
check "AUR app removed"                    bash -c '! pacman -Q malta-aur-app'
check "unused AUR deps removed too"        bash -c '! pacman -Q malta-aur-lib && ! pacman -Q malta-aur-prov'
check "repo package and its dep removed"   bash -c '! pacman -Q hello-malta && ! pacman -Q libdep-malta'
check "origins record cleaned up"          bash -c '! grep -Eq "testapp|malta-aur-app|deb-hello" /home/gabe/.local/state/malta/origins.tsv'

printf '\n\033[1m%d passed, %d failed\033[0m\n' "$PASS" "$FAIL"
[ "$FAIL" -eq 0 ]
