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
  part = title: {
    inherit title;
    requires = [ "features.gaming" ];
  };
in
{
  options.dome.features.gaming = {
    enable = switch false "Play games: the parts below, each with its own switch.";
    gamemode.enable = switch cfg.enable "GameMode raises a game's priority while it runs.";
    mangohud.enable = switch cfg.enable "MangoHud draws frame rate and load over a game.";
    ntsync.enable = switch cfg.enable "The kernel's Windows sync primitives, which Wine and Proton use when present.";
    controllers.enable = switch cfg.enable "Access rules for common controllers.";
    gamescope.enable = switch false "Gamescope, a small compositor to start a game in.";
    steam.enable = switch false "Steam. It is unfree: turning this on accepts its licence.";
    protonGe.enable = switch false "Proton-GE as a compatibility tool in Steam.";
    protonCachyos.enable = switch false "Proton-CachyOS as a compatibility tool in Steam.";
    wine.enable = switch false "Wine with 32-bit support, and umu to run Proton outside Steam.";
    heroic.enable = switch false "Heroic, a launcher for Epic, GOG and Amazon games.";
    lowLatencyAudio.enable = switch false "A shorter audio buffer. It can crackle on a loaded machine.";
    lact.enable = switch false "GPU monitoring with LACT. Dome sets no overclock or undervolt.";
  };

  config = lib.mkMerge [
    {
      dome.catalog = {
        "features.gaming" = {
          title = "Gaming";
          requires = [ "desktop" ];
        };
        "features.gaming.gamemode" = part "GameMode";
        "features.gaming.mangohud" = part "MangoHud";
        "features.gaming.ntsync" = part "NTSYNC";
        "features.gaming.controllers" = part "Controllers";
        "features.gaming.gamescope" = part "Gamescope";
        "features.gaming.steam" = part "Steam";
        "features.gaming.protonGe" = part "Proton-GE" // {
          requires = [ "features.gaming.steam" ];
        };
        "features.gaming.protonCachyos" = part "Proton-CachyOS" // {
          requires = [ "features.gaming.steam" ];
        };
        "features.gaming.wine" = part "Wine";
        "features.gaming.heroic" = part "Heroic";
        "features.gaming.lowLatencyAudio" = part "Low latency audio";
        "features.gaming.lact" = part "LACT";
      };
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
