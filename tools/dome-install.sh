flake=/etc/dome/flake
usage() {
	echo "usage: dome-install --disk /dev/disk/by-id/ID --edition dome|agent --user NAME [--hardware pc] [--yes]" >&2
	exit 2
}

disk="" edition="" user="" yes=0 hardware=""
while [ $# -gt 0 ]; do
	case "$1" in
	--disk) disk=${2:-}; shift ;;
	--edition) edition=${2:-}; shift ;;
	--user) user=${2:-}; shift ;;
	--hardware) hardware=${2:-}; shift ;;
	--yes) yes=1 ;;
	*) usage ;;
	esac
	shift
done

[ "$(id -u)" = 0 ] || { echo "run dome-install as root" >&2; exit 1; }
case "$disk" in /dev/disk/by-id/?* | /dev/disk/by-path/?* | /dev/vd[a-z]) ;; *) usage ;; esac
case "$edition" in dome | agent) ;; *) usage ;; esac
case "$hardware" in "" | pc) ;; *) usage ;; esac
[[ $user =~ ^[a-z_][a-z0-9_-]*$ ]] || usage
[ -b "$disk" ] || { echo "$disk is not a disk" >&2; exit 1; }
real=$(readlink -f "$disk")
[ "$(lsblk -dno TYPE "$real")" = disk ] || { echo "$disk is a partition, name the whole disk" >&2; exit 1; }
if lsblk -no MOUNTPOINTS "$real" | grep -q .; then
	echo "$disk is in use" >&2
	exit 1
fi

lsblk -o NAME,SIZE,MODEL,SERIAL,FSTYPE,LABEL "$real"
if [ "$yes" = 0 ]; then
	read -r -p "Everything on $disk will be erased. Type the disk path again to go on: " answer
	[ "$answer" = "$disk" ] || { echo "nothing changed"; exit 1; }
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
jq -n '{version: 1, packages: [], flatpaks: [], features: {}}' >"$work/malta.json"
cat >"$work/flake.nix" <<EOF
{
  inputs.dome.url = "path:/etc/dome/flake";
  outputs = { dome, ... }: {
    nixosConfigurations.default = dome.nixosConfigurations.$edition.extendModules {
      modules = [
        ./machine.nix
        { dome.malta.manifest = ./malta.json; }
      ] ++ $([ "$hardware" = pc ] && echo '[ dome.nixosModules.kaby-lake-rtx3070 ]' || echo '[ ]');
    };
  };
}
EOF
cat >"$work/machine.nix" <<EOF
{
  dome.user = "$user";
  dome.disk.device = "$disk";
  networking.hostName = "dome";
}
EOF

disko --mode destroy,format,mount --yes-wipe-all-disks --flake "path:$work#default"
mkdir -p /mnt/etc/nixos /mnt/etc/dome
cp -rL "$flake" /mnt/etc/nixos/dome
sed -i 's#path:/etc/dome/flake#path:./dome#' "$work/flake.nix"
cp "$work"/{flake.nix,machine.nix,malta.json} /mnt/etc/nixos/
nix --extra-experimental-features "nix-command flakes" flake lock path:/mnt/etc/nixos
nixos-install --root /mnt --flake "path:/mnt/etc/nixos#default" --no-root-passwd --no-channel-copy
echo "installed. Set the password: nixos-enter --root /mnt -c 'passwd $user'"
