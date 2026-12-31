{
  config,
  lib,
  options,
  pkgs,
  ...
}:
let
  cfg = config.dome;
  malta = cfg.malta;
  empty = {
    version = 1;
    packages = [ ];
    flatpaks = [ ];
    features = { };
  };
  manifest = empty // lib.optionalAttrs (malta.manifest != null) (lib.importJSON malta.manifest);
  unknown = lib.subtractLists (lib.attrNames cfg.catalog) (lib.attrNames manifest.features);
  chosen = key: lib.mkIf (malta.chosen ? ${key}) (lib.mkOverride 900 malta.chosen.${key});
  features = lib.mapAttrsRecursiveCond (tree: !(lib.isOption tree)) (
    path: _: chosen (lib.concatStringsSep "." ([ "features" ] ++ lib.init path))
  ) options.dome.features;
  resolve = import ../malta/resolve.nix { inherit lib; };
  lock = dirOf malta.manifest + "/flake.lock";
in
{
  options.dome.malta = {
    chosen = lib.mkOption {
      internal = true;
      readOnly = true;
      type = lib.types.attrs;
      default = manifest.features;
      description = "What the manifest sets, by catalog name.";
    };
    enable = lib.mkEnableOption "Malta, the package and configuration command";
    manifest = lib.mkOption {
      type = lib.types.nullOr lib.types.path;
      default = null;
      description = "The system manifest Malta writes: packages, flatpaks and features as plain JSON.";
    };
    flake = lib.mkOption {
      type = lib.types.str;
      default = "/etc/nixos";
      description = "The folder with the machine's flake and its malta.json.";
    };
  };

  config = lib.mkIf malta.enable {
    dome = {
      inherit features;
      desktop.enable = chosen "desktop";
      virtualization.enable = chosen "virtualization";
      development.enable = chosen "development";
      performance.kernel = chosen "performance.kernel";
      performance.scheduler = chosen "performance.scheduler";
      maintenance.enable = chosen "maintenance";
    };

    assertions = [
      {
        assertion = manifest.version == 1;
        message = "malta: manifest version ${toString manifest.version} is newer than this Dome";
      }
      {
        assertion = unknown == [ ];
        message = "malta: unknown feature in the manifest: ${toString unknown}";
      }
      {
        assertion = lib.subtractLists [
          "version"
          "packages"
          "flatpaks"
          "features"
        ] (lib.attrNames manifest) == [ ];
        message = "malta: unknown key in the manifest";
      }
      {
        assertion = manifest.flatpaks == [ ] || config.services.flatpak.enable;
        message = "malta: Flathub apps need dome.features.flatpak.enable";
      }
    ];

    environment = {
      systemPackages = [ cfg.packages.malta ] ++ resolve pkgs manifest.packages;
      etc = {
        "dome/malta/env.nix".source = ../malta/env.nix;
        "dome/malta/resolve.nix".source = ../malta/resolve.nix;
        "dome/malta/index.nix".source = ../malta/index.nix;
        "dome/malta/options.nix".source = ../malta/options.nix;
        "dome/malta/unfree.json".text = builtins.toJSON cfg.unfree;
        "dome/malta/nixpkgs".source = cfg.nixpkgs;
        "dome/malta/flake".text = malta.flake;
        "dome/malta/active.json".text = builtins.toJSON manifest;
      }
      // lib.optionalAttrs (builtins.isPath malta.manifest && builtins.pathExists lock) {
        "dome/malta/flake.lock".text = builtins.readFile lock;
      };
      extraInit = ''
        export PATH="$HOME/.local/state/malta/profile/bin:$PATH"
        export XDG_DATA_DIRS="$HOME/.local/state/malta/profile/share:$XDG_DATA_DIRS"
      '';
    };

    services.flatpak = lib.mkIf (config.services.flatpak.enable) {
      packages = map (appId: {
        inherit appId;
        origin = "flathub";
      }) manifest.flatpaks;
      uninstallUnmanaged = false;
      update.auto = {
        enable = true;
        onCalendar = "weekly";
      };
    };
  };
}
