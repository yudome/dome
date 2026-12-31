{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.dome.features;
  switch =
    description:
    lib.mkOption {
      type = lib.types.bool;
      default = false;
      inherit description;
    };
  harnesses = {
    claude = {
      title = "Claude Code";
      package = pkgs.claude-code;
      unfree = [ "claude-code" ];
    };
    codex = {
      title = "Codex";
      package = pkgs.codex;
    };
    opencode = {
      title = "OpenCode";
      package = pkgs.opencode;
    };
    pi = {
      title = "Pi";
      package = pkgs.pi-coding-agent;
    };
  };
in
{
  imports = [ ./gaming.nix ];

  options.dome.features = {
    flatpak.enable = switch "Apps from Flathub, next to the ones from nixpkgs.";
    advancedTooling.enable = switch "Extra terminal tools: lazygit, btop, strace, a second terminal.";
    containers.enable = switch "Rootless Podman, also answering to the docker command.";
    compatibility.enable = switch "Run programs built for other distributions, and AppImages.";
    localAI.enable = switch "Ollama for local models, on this machine only.";
    remoteAccess.enable = switch "Reach this machine over Tailscale and SSH keys.";
    harnesses = lib.mapAttrs (_: tool: {
      enable = switch "${tool.title}, a coding agent for the terminal.";
    }) harnesses;
  };

  config = lib.mkMerge [
    {
      dome.catalog = {
        "features.flatpak" = {
          title = "Flatpak";
          requires = [ "desktop" ];
        };
        "features.advancedTooling".title = "Advanced tools";
        "features.containers".title = "Containers";
        "features.compatibility".title = "Foreign programs";
        "features.localAI".title = "Local models";
        "features.remoteAccess".title = "Remote access";
      }
      // lib.mapAttrs' (name: tool: lib.nameValuePair "features.harnesses.${name}" { inherit (tool) title; }) harnesses;

      environment.systemPackages = lib.concatLists (
        lib.mapAttrsToList (name: tool: lib.optional cfg.harnesses.${name}.enable tool.package) harnesses
      );
      dome.unfree = lib.concatLists (
        lib.mapAttrsToList (name: tool: lib.optionals cfg.harnesses.${name}.enable (tool.unfree or [ ])) harnesses
      );
    }
    (lib.mkIf cfg.flatpak.enable { services.flatpak.enable = true; })
    (lib.mkIf cfg.advancedTooling.enable {
      environment.systemPackages = [
        pkgs.alacritty
        pkgs.lazygit
        pkgs.btop
        pkgs.strace
        pkgs.nix-tree
      ];
    })
    (lib.mkIf cfg.containers.enable {
      virtualisation.podman = {
        enable = true;
        dockerCompat = true;
        defaultNetwork.settings.dns_enabled = true;
      };
    })
    (lib.mkIf cfg.compatibility.enable {
      programs.nix-ld.enable = true;
      programs.appimage = {
        enable = true;
        binfmt = true;
      };
    })
    (lib.mkIf cfg.localAI.enable {
      services.ollama = {
        enable = true;
        host = "127.0.0.1";
      };
    })
    (lib.mkIf cfg.remoteAccess.enable {
      services.tailscale.enable = true;
      services.openssh = {
        enable = true;
        openFirewall = false;
        settings = {
          PasswordAuthentication = false;
          KbdInteractiveAuthentication = false;
          PermitRootLogin = "no";
        };
      };
      networking.firewall.interfaces.tailscale0.allowedTCPPorts = [ 22 ];
    })
  ];
}
