{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.dome.maintenance;
  presets = {
    minimal = {
      keepGenerations = 3;
      keepDays = 3;
      schedule = "daily";
    };
    balanced = {
      keepGenerations = 5;
      keepDays = 14;
      schedule = "weekly";
    };
    development = {
      keepGenerations = 10;
      keepDays = 30;
      schedule = "weekly";
    };
  };
  preset = presets.${cfg.preset};
  gib = 1024 * 1024 * 1024;
  clean = config.programs.nh.clean;
  settings = config.nix.settings;
  loader = config.boot.loader;
  runtime = {
    YUDAE_VM_IDLE_DESTROY_MS = toString (cfg.vmIdleHours * 60 * 60 * 1000);
    DOME_BUILD_DISK_GB = toString cfg.buildCacheGb;
  };
in
{
  options.dome.maintenance = {
    enable = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Conservative automatic maintenance: old Nix generations, store settings, logs and caches. Independent of Malta.";
    };
    preset = lib.mkOption {
      type = lib.types.enum (lib.attrNames presets);
      default = "balanced";
      description = "Convenience preset for retention and schedule; every setting below can still be changed alone.";
    };
    keepGenerations = lib.mkOption {
      type = lib.types.ints.positive;
      default = preset.keepGenerations;
      defaultText = "from the preset";
      description = "Generations nh keeps regardless of age.";
    };
    keepDays = lib.mkOption {
      type = lib.types.ints.positive;
      default = preset.keepDays;
      defaultText = "from the preset";
      description = "Days of generations nh keeps regardless of count.";
    };
    buildCacheGb = lib.mkOption {
      type = lib.types.ints.positive;
      default = 40;
      description = "Dome's Buck2/NativeLink cache budget in GB (DOME_BUILD_DISK_GB).";
    };
    installTools = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Install nvd for comparing generations and ncdu for disk inspection.";
    };
    vmIdleHours = lib.mkOption {
      type = lib.types.ints.positive;
      default = 24;
      description = "Hours a stopped or idle disposable VM is kept before Dome removes it (YUDAE_VM_IDLE_DESTROY_MS).";
    };
  };

  config = lib.mkMerge [
    { dome.catalog.maintenance = { title = "Automatic maintenance"; }; }
    (lib.mkIf cfg.enable {
      assertions = [
        {
          assertion = settings.min-free < settings.max-free;
          message = "nix.settings.max-free must be larger than min-free";
        }
      ];

      programs.nh = {
        enable = lib.mkDefault true;
        clean = {
          enable = lib.mkDefault true;
          dates = lib.mkDefault preset.schedule;
          extraArgs = lib.mkDefault "--keep ${toString cfg.keepGenerations} --keep-since ${toString cfg.keepDays}d";
        };
      };
      nix.settings = {
        auto-optimise-store = lib.mkDefault true;
        min-free = lib.mkDefault (5 * gib);
        max-free = lib.mkDefault (20 * gib);
      };
      boot.loader.systemd-boot.configurationLimit = lib.mkDefault 10;
      boot.loader.grub.configurationLimit = lib.mkDefault 10;

      services.journald.settings.Journal.SystemMaxUse = lib.mkDefault "1G";
      systemd.coredump.settings.Coredump.MaxUse = lib.mkDefault "1G";
      environment.variables.DOME_BUILD_DISK_GB = lib.mkDefault runtime.DOME_BUILD_DISK_GB;
      environment.systemPackages = lib.optionals cfg.installTools [
        pkgs.nvd
        pkgs.ncdu
      ];
      environment.etc."dome/maintenance.json".text = builtins.toJSON {
        inherit (cfg) keepGenerations keepDays vmIdleHours;
        buildCacheGb = lib.toInt config.environment.variables.DOME_BUILD_DISK_GB;
        schedule = if clean.enable then clean.dates else "off";
        minFree = settings.min-free;
        maxFree = settings.max-free;
        deduplicate = settings.auto-optimise-store;
        bootEntries = if loader.systemd-boot.enable then loader.systemd-boot.configurationLimit else loader.grub.configurationLimit;
        journalMaxUse = config.services.journald.settings.Journal.SystemMaxUse;
        coredumpMaxUse = config.systemd.coredump.settings.Coredump.MaxUse;
      };

      systemd.timers = lib.mkIf clean.enable { nh-clean.timerConfig.RandomizedDelaySec = lib.mkDefault "30m"; };
      systemd.user.services = lib.mkIf config.dome.desktop.enable { yudaemond.environment = runtime; };
      systemd.services.yudae-agent = lib.mkIf config.dome.guest.enable { environment = runtime; };

      systemd.services.dome-flatpak-unused = lib.mkIf config.services.flatpak.enable {
        description = "Remove unused Flatpak runtimes";
        startAt = clean.dates;
        path = [ pkgs.flatpak ];
        serviceConfig = {
          Type = "oneshot";
          ExecStart = "${pkgs.flatpak}/bin/flatpak uninstall --unused -y";
        };
      };
    })
  ];
}
