{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.dome;
in
{
  options.dome = {
    edition = lib.mkOption {
      type = lib.types.enum [
        "dome"
        "agent"
      ];
      description = "The Dome edition this machine runs.";
    };
    user = lib.mkOption {
      type = lib.types.strMatching "[a-z_][a-z0-9_-]*";
      default = "user";
      description = "The login user Dome sets up.";
    };
    packages = lib.mkOption {
      type = lib.types.attrsOf lib.types.package;
      description = "The Dome builds this machine runs.";
    };
    nixpkgs = lib.mkOption {
      type = lib.types.path;
      description = "The pinned nixpkgs that Malta resolves packages from.";
    };
    unfree = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = "The unfree package names this machine accepts. Nothing else unfree evaluates.";
    };
    checkout = lib.mkOption {
      type = lib.types.str;
      default = "/etc/dome/source";
      description = "The tree Dome reads its config, plugins and assets from. A live checkout replaces the packaged one.";
    };
  };

  config = {
    nixpkgs.config.allowUnfreePredicate = pkg: builtins.elem (lib.getName pkg) cfg.unfree;
    system.stateVersion = lib.mkDefault "27.05";

    nix = {
      channel.enable = false;
      settings = {
        experimental-features = [
          "nix-command"
          "flakes"
        ];
        auto-optimise-store = true;
        trusted-users = [ "root" ];
        substituters = [ "https://cache.lantian.pub/lantian" ];
        trusted-public-keys = [ "lantian:WVGO7vsRMSEN+h7Lp7kv6SAmrkEXgUGbbXm7jMDjBuQ=" ];
      };
      gc = {
        automatic = lib.mkDefault true;
        dates = "weekly";
        options = "--delete-older-than 30d";
      };
      daemonCPUSchedPolicy = "batch";
      daemonIOSchedClass = "idle";
    };

    users.users.${cfg.user} = {
      isNormalUser = true;
      extraGroups = [
        "wheel"
        "video"
        "render"
        "input"
      ];
    };

    networking = {
      hostName = lib.mkOverride 1200 "dome";
      useNetworkd = lib.mkDefault (!config.networking.networkmanager.enable);
      nftables.enable = true;
      firewall.enable = true;
    };
    systemd.network.wait-online.enable = false;

    programs.nix-index-database.comma.enable = true;
    programs.command-not-found.enable = false;

    environment = {
      etc."dome/source".source = "${cfg.packages.source}/share/dome";
      sessionVariables.DOTFILES_REPO = cfg.checkout;
      systemPackages = [
        cfg.packages.dome
        pkgs.git
        pkgs.jq
        pkgs.ripgrep
        pkgs.unzip
        pkgs.wget
      ];
    };

    i18n.defaultLocale = lib.mkDefault "C.UTF-8";
  };
}
