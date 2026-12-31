{
  pkgs,
  lib,
  system',
  edition,
}:
let
  stub = pkgs.writeShellScriptBin "yudaemond" "exec sleep infinity";
  machine =
    extra:
    system' [
      edition
      extra
      {
        fileSystems."/" = {
          device = "/dev/disk/by-label/elsewhere";
          fsType = "btrfs";
        };
        boot.loader.grub.enable = false;
        dome.malta.enable = false;
        dome.packages = lib.genAttrs [ "dome" "oculus" "nativelink" ] (_: stub) // {
          source = pkgs.runCommand "dome-source" { passthru.runtime = [ ]; } ''
            mkdir -p $out/share/dome
            cp -r ${../../config} $out/share/dome/config
            cp -r ${../../settings} $out/share/dome/settings
          '';
        };
      }
    ];
  attempt = import ../../apps/malta/src/core/try.nix;
  good = machine { };
  broken = machine {
    systemd.services.broken = {
      wantedBy = [ "multi-user.target" ];
      serviceConfig.Type = "oneshot";
      script = "exit 1";
    };
  };
in
pkgs.runCommand "boot-try"
  {
    passed = attempt good;
    refused = pkgs.testers.testBuildFailure (attempt broken);
    nativeBuildInputs = [ pkgs.jq ];
  }
  ''
    jq -e '.candidate == "${good.config.system.build.toplevel}" and .guest != .candidate and .sameHardware == false' $passed
    grep -F '"broken.service"' $refused/testBuildFailure.log
    touch $out
  ''
