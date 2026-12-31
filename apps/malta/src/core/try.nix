machine:
let
  candidate = machine.config.system.build.toplevel;
  inherit (machine) pkgs;
  guest = machine.extendModules {
    modules = [
      (
        {
          config,
          lib,
          modulesPath,
          ...
        }:
        {
          imports = [ "${modulesPath}/virtualisation/qemu-vm.nix" ];
          dome.performance.kernel = lib.mkForce "stock";
          dome.hardware.nvidia.enable = lib.mkForce false;
          services.btrfs.autoScrub.enable = lib.mkForce false;
          specialisation = lib.mkForce { };
          services.flatpak.packages = lib.mkForce [ ];
          virtualisation = {
            memorySize = 3072;
            cores = 2;
            diskSize = 8192;
            writableStore = true;
          };
          systemd.services.dome-try = {
            wantedBy = [ "multi-user.target" ];
            path = [ pkgs.jq ];
            script = ''
              state=$(timeout 300 systemctl is-system-running --wait || true)
              failed=$(systemctl list-units --failed --plain --no-legend | cut -d ' ' -f 1)
              jq -n --arg state "$state" --arg failed "$failed" '{
                state: $state,
                failed: ($failed | split("\n") | map(select(. != "")))
              }' > /tmp/xchg/new
              mv /tmp/xchg/new /tmp/xchg/seen.json
              sync
              systemctl poweroff
            '';
          };
        }
      )
    ];
  };
in
pkgs.runCommand "malta-try"
  {
    requiredSystemFeatures = [ "kvm" ];
    nativeBuildInputs = [ pkgs.jq ];
  }
  ''
    export USE_TMPDIR=1 NIX_DISK_IMAGE=$TMPDIR/disk.qcow2
    timeout 900 ${guest.config.system.build.vm}/bin/run-*-vm -display none || true
    [ -s xchg/seen.json ] || { echo "the guest never finished starting"; exit 1; }
    cat xchg/seen.json
    jq -e '.state == "running" and .failed == []' xchg/seen.json > /dev/null
    jq '. + {
      candidate: "${candidate}",
      guest: "${guest.config.system.build.toplevel}",
      sameHardware: false
    }' xchg/seen.json > $out
  ''
