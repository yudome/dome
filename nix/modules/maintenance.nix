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
  mib = 1024 * 1024;
in
{
  options.dome.maintenance = {
    enable = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Conservative automatic maintenance: old Nix generations, store settings, logs and caches. Independent of Malta.";
    };
    preset = lib.mkOption {
      type = lib.types.enum [
        "minimal"
        "balanced"
        "development"
      ];
      default = "balanced";
      description = "Convenience preset for retention and schedule; every setting below can still be changed alone.";
    };
    keepGenerations = lib.mkOption {
      type = lib.types.ints.positive;
      default = 5;
      description = "Generations nh keeps regardless of age.";
    };
    keepDays = lib.mkOption {
      type = lib.types.ints.positive;
      default = 14;
      description = "Days of generations nh keeps regardless of count.";
    };
    schedule = lib.mkOption {
      type = lib.types.enum [
        "daily"
        "weekly"
      ];
      default = "weekly";
      description = "How often the nh cleanup timer runs.";
    };
    deduplicate = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Deduplicate identical files in the Nix store with native auto-optimise-store.";
    };
    minFree = lib.mkOption {
      type = lib.types.ints.positive;
      default = 5 * 1024 * mib;
      description = "Bytes Nix tries to free when a build sees less free space than this (5 GiB default).";
    };
    maxFree = lib.mkOption {
      type = lib.types.ints.positive;
      default = 20 * 1024 * mib;
      description = "Bytes Nix stops freeing at when minFree triggers (20 GiB default). Keep it above minFree and within the filesystem.";
    };
    bootEntries = lib.mkOption {
      type = lib.types.ints.positive;
      default = 10;
      description = "Boot entries kept by systemd-boot or GRUB. Generations themselves are cleaned by nh, not by this limit.";
    };
    journalMaxUse = lib.mkOption {
      type = lib.types.str;
      default = "1G";
      description = "systemd-journald SystemMaxUse= value.";
    };
    coredumpMaxUse = lib.mkOption {
      type = lib.types.str;
      default = "1G";
      description = "systemd-coredump MaxUse= value.";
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
      dome.maintenance = {
        keepGenerations = lib.mkDefault preset.keepGenerations;
        keepDays = lib.mkDefault preset.keepDays;
        schedule = lib.mkDefault preset.schedule;
      };

      assertions = [
        {
          assertion = cfg.minFree < cfg.maxFree;
          message = "dome.maintenance.maxFree must be larger than minFree";
        }
        {
          assertion = cfg.maxFree <= 100 * 1024 * mib;
          message = "dome.maintenance.maxFree above 100 GiB is not a sensible build threshold";
        }
        {
          assertion = !config.nix.gc.automatic;
          message = "dome.maintenance uses nh for periodic cleanup; nix.gc.automatic would run a second cleanup, so turn dome.maintenance.enable off first";
        }
      ];

      programs.nh = {
        enable = lib.mkOverride 900 true;
        clean = {
          enable = lib.mkOverride 900 true;
          dates = lib.mkOverride 900 cfg.schedule;
          extraArgs = lib.mkOverride 900 "--keep ${toString cfg.keepGenerations} --keep-since ${toString cfg.keepDays}d";
        };
      };
      nix.gc.automatic = lib.mkOverride 900 false;
      nix.settings = {
        auto-optimise-store = lib.mkOverride 900 cfg.deduplicate;
        min-free = lib.mkOverride 900 cfg.minFree;
        max-free = lib.mkOverride 900 cfg.maxFree;
      };
      boot.loader.systemd-boot.configurationLimit = lib.mkIf config.boot.loader.systemd-boot.enable (lib.mkOverride 900 cfg.bootEntries);
      boot.loader.grub.configurationLimit = lib.mkIf config.boot.loader.grub.enable (lib.mkOverride 900 cfg.bootEntries);

      services.journald.settings.Journal.SystemMaxUse = lib.mkOverride 900 cfg.journalMaxUse;
      systemd.coredump.settings.Coredump.MaxUse = lib.mkOverride 900 cfg.coredumpMaxUse;
      environment.variables.DOME_BUILD_DISK_GB = lib.mkOverride 900 (toString cfg.buildCacheGb);
      environment.systemPackages = lib.optionals cfg.installTools [
        pkgs.nvd
        pkgs.ncdu
      ];
      environment.etc."dome/maintenance.json".text = builtins.toJSON {
        inherit (cfg)
          keepGenerations
          keepDays
          schedule
          deduplicate
          minFree
          maxFree
          bootEntries
          journalMaxUse
          coredumpMaxUse
          buildCacheGb
          vmIdleHours
          ;
        enabled = true;
      };

      systemd.timers.nh-clean.timerConfig.RandomizedDelaySec = "30m";

      systemd.user.services.yudaemond.environment = lib.mkIf config.dome.desktop.enable {
        YUDAE_VM_IDLE_DESTROY_MS = toString (cfg.vmIdleHours * 60 * 60 * 1000);
        DOME_BUILD_DISK_GB = toString cfg.buildCacheGb;
      };
      systemd.services.yudae-agent.environment = lib.mkIf config.dome.guest.enable {
        YUDAE_VM_IDLE_DESTROY_MS = toString (cfg.vmIdleHours * 60 * 60 * 1000);
        DOME_BUILD_DISK_GB = toString cfg.buildCacheGb;
      };

      systemd.services.dome-flatpak-unused = lib.mkIf config.services.flatpak.enable {
        description = "Remove unused Flatpak runtimes";
        startAt = cfg.schedule;
        path = [ pkgs.flatpak ];
        serviceConfig = {
          Type = "oneshot";
          ExecStart = "${pkgs.flatpak}/bin/flatpak uninstall --unused -y";
        };
      };
    })
  ];
}
