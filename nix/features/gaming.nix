{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.dome.features.gaming;
  switch =
    default: description:
    lib.mkOption {
      type = lib.types.bool;
      inherit default description;
    };
  parts = {
    gamemode = { title = "GameMode"; default = cfg.enable; description = "GameMode raises a game's priority while it runs."; };
    mangohud = { title = "MangoHud"; default = cfg.enable; description = "MangoHud draws frame rate and load over a game."; };
    ntsync = { title = "NTSYNC"; default = cfg.enable; description = "The kernel's Windows sync primitives, which Wine and Proton use when present."; };
    controllers = { title = "Controllers"; default = cfg.enable; description = "Access rules for common controllers."; };
    gamescope = { title = "Gamescope"; default = false; description = "Gamescope, a small compositor to start a game in."; };
    steam = { title = "Steam"; default = false; description = "Steam. It is unfree: turning this on accepts its licence."; };
    protonGe = { title = "Proton-GE"; default = false; description = "Proton-GE as a compatibility tool in Steam."; requires = [ "features.gaming.steam" ]; };
    protonCachyos = { title = "Proton-CachyOS"; default = false; description = "Proton-CachyOS as a compatibility tool in Steam."; requires = [ "features.gaming.steam" ]; };
    wine = { title = "Wine"; default = false; description = "Wine with 32-bit support, and umu to run Proton outside Steam."; };
    heroic = { title = "Heroic"; default = false; description = "Heroic, a launcher for Epic, GOG and Amazon games."; };
    lowLatencyAudio = { title = "Low latency audio"; default = false; description = "A shorter audio buffer. It can crackle on a loaded machine."; };
    lact = { title = "LACT"; default = false; description = "GPU monitoring with LACT. Dome sets no overclock or undervolt."; };
  };
in
{
  options.dome.features.gaming = {
    enable = switch false "Play games: the parts below, each with its own switch.";
  } // lib.mapAttrs (_: part: { enable = switch part.default part.description; }) parts;

  config = lib.mkMerge [
    {
      dome.catalog = {
        "features.gaming" = {
          title = "Gaming";
          requires = [ "desktop" ];
        };
      } // lib.mapAttrs' (name: part: lib.nameValuePair "features.gaming.${name}" {
        inherit (part) title;
        requires = part.requires or [ "features.gaming" ];
      }) parts;
    }
    (lib.mkIf cfg.enable {
      hardware.graphics.enable32Bit = true;
      environment.systemPackages = [ pkgs.vulkan-tools ];
    })
    (lib.mkIf cfg.gamemode.enable { programs.gamemode.enable = true; })
    (lib.mkIf cfg.mangohud.enable { environment.systemPackages = [ pkgs.mangohud ]; })
    (lib.mkIf cfg.ntsync.enable { boot.kernelModules = [ "ntsync" ]; })
    (lib.mkIf cfg.controllers.enable {
      hardware.uinput.enable = true;
      services.udev.packages = [ pkgs.game-devices-udev-rules ];
    })
    (lib.mkIf cfg.gamescope.enable { programs.gamescope.enable = true; })
    (lib.mkIf cfg.steam.enable {
      dome.unfree = [
        "steam"
        "steam-unwrapped"
      ];
      programs.steam = {
        enable = true;
        extraCompatPackages =
          lib.optional cfg.protonGe.enable pkgs.proton-ge-bin
          ++ lib.optional cfg.protonCachyos.enable pkgs.proton-cachyos-bin;
      };
    })
    (lib.mkIf cfg.wine.enable {
      environment.systemPackages = [
        pkgs.wineWow64Packages.stable
        pkgs.umu-launcher
      ];
    })
    (lib.mkIf cfg.heroic.enable { environment.systemPackages = [ pkgs.heroic ]; })
    (lib.mkIf cfg.lowLatencyAudio.enable {
      services.pipewire.lowLatency = {
        enable = true;
        quantum = 128;
      };
    })
    (lib.mkIf cfg.lact.enable { services.lact.enable = true; })
  ];
}
