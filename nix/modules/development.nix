{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.dome;
  dev = cfg.development;
  cache = import ../cachix.nix;
in
{
  options.dome.development = {
    enable = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Work on Dome here: the build cache service, direnv, jj and gh.";
    };
    cachix = {
      name = lib.mkOption {
        type = lib.types.nullOr lib.types.str;
        default = cache.name;
        description = "The Dome Cachix cache. Null until the cache exists.";
      };
      publicKey = lib.mkOption {
        type = lib.types.nullOr lib.types.str;
        default = cache.publicKey;
      };
    };
  };

  config = lib.mkMerge [
    { dome.catalog.development.title = "Development"; }
    (lib.mkIf dev.enable {
      assertions = [
        {
          assertion = (dev.cachix.name == null) == (dev.cachix.publicKey == null);
          message = "dome.development.cachix needs both name and publicKey, so no unsigned cache is ever trusted";
        }
      ];
      nix.settings = lib.mkIf (dev.cachix.name != null) {
        substituters = [ "https://${dev.cachix.name}.cachix.org" ];
        trusted-public-keys = [ dev.cachix.publicKey ];
      };
      programs.direnv = {
        enable = true;
        nix-direnv.enable = true;
      };
      systemd.user.slices.dome-build.sliceConfig = {
        CPUWeight = 50;
        IOWeight = 50;
      };
      environment.systemPackages = [
        pkgs.gh
        pkgs.jujutsu
        cfg.packages.nativelink
      ];
    })
  ];
}
