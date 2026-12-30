{ config, lib, ... }:
let
  cfg = config.dome.disk;
in
{
  options.dome.disk.device = lib.mkOption {
    type = lib.types.strMatching "/dev/disk/by-(id|path)/.+|/dev/vd[a-z]";
    default = "/dev/disk/by-id/unset";
    description = "The one disk the installer erases. A stable id, never /dev/sda style names.";
  };

  config = {
    disko.devices.disk.main = {
      type = "disk";
      inherit (cfg) device;
      content = {
        type = "gpt";
        partitions = {
          ESP = {
            size = "2G";
            type = "EF00";
            content = {
              type = "filesystem";
              format = "vfat";
              mountpoint = "/boot";
              mountOptions = [ "umask=0077" ];
            };
          };
          root = {
            size = "100%";
            content = {
              type = "btrfs";
              extraArgs = [ "-f" ];
              subvolumes =
                lib.mapAttrs
                  (_: mountpoint: {
                    inherit mountpoint;
                    mountOptions = [
                      "compress=zstd:1"
                      "noatime"
                    ];
                  })
                  {
                    "/@" = "/";
                    "/@home" = "/home";
                    "/@nix" = "/nix";
                    "/@log" = "/var/log";
                  };
            };
          };
        };
      };
    };
    boot.loader = {
      systemd-boot.enable = lib.mkDefault true;
      efi.canTouchEfiVariables = lib.mkDefault true;
    };
    services.btrfs.autoScrub.enable = true;
  };
}
