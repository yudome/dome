{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.dome.performance;
  scx = lib.hasPrefix "scx_" cfg.scheduler;
  flavour = if cfg.scheduler == "bore" then "bore" else "latest";
  suffix = lib.optionalString (cfg.level != "v1") "-x86_64-${cfg.level}";
in
{
  options.dome.performance = {
    enable = lib.mkOption {
      type = lib.types.bool;
      default = true;
    };
    kernel = lib.mkOption {
      type = lib.types.enum [
        "cachyos"
        "stock"
      ];
      default = "cachyos";
      description = "The CachyOS kernel, or the stock NixOS one. The stock one always stays in the boot menu.";
    };
    level = lib.mkOption {
      type = lib.types.enum [
        "v1"
        "v2"
        "v3"
        "v4"
      ];
      default = "v1";
      description = "The x86-64 level of the kernel. Hardware profiles raise it; general images stay on v1.";
    };
    scheduler = lib.mkOption {
      type = lib.types.enum [
        "auto"
        "eevdf"
        "bore"
        "scx_lavd"
        "scx_bpfland"
      ];
      default = "auto";
      description = "The CPU scheduler. auto is the kernel's own EEVDF until another one measures better.";
    };
  };

  config = lib.mkMerge [
    {
      dome.catalog = {
        "performance.kernel" = {
          title = "Kernel";
          restart = "reboot";
        };
        "performance.scheduler" = {
          title = "CPU scheduler";
          restart = "reboot";
        };
      };
      assertions = [
        {
          assertion = cfg.scheduler == "bore" -> cfg.kernel == "cachyos";
          message = "the bore scheduler comes with the CachyOS kernel only";
        }
      ];
    }
    (lib.mkIf cfg.enable {
    boot.kernelPackages = lib.mkOverride 900 (
      if cfg.kernel == "cachyos" then
        pkgs.cachyosKernels."linuxPackages-cachyos-${flavour}-lto${suffix}"
      else
        pkgs.linuxPackages_latest
    );

    specialisation = lib.mkIf (cfg.kernel == "cachyos" && !config.dome.guest.enable) {
      stock-kernel.configuration.dome.performance.kernel = lib.mkForce "stock";
    };

    services.scx-loader = lib.mkIf scx {
      enable = true;
      config.default_sched = cfg.scheduler;
    };
    systemd.services.scx_loader = lib.mkIf scx {
      unitConfig.ConditionPathIsDirectory = "/sys/kernel/sched_ext";
    };

    zramSwap = {
      enable = true;
      algorithm = "zstd";
      memoryPercent = lib.mkDefault 50;
    };
    boot.kernelParams = [ "zswap.enabled=0" ];
    boot.kernel.sysctl = {
      "vm.swappiness" = 100;
      "vm.page-cluster" = 0;
    };
    systemd.tmpfiles.rules = [ "w /sys/kernel/mm/transparent_hugepage/enabled - - - - madvise" ];

    services.fstrim.enable = true;
    services.udev.extraRules = ''
      ACTION=="add|change", KERNEL=="nvme[0-9]*n[0-9]*", ENV{DEVTYPE}=="disk", ATTR{queue/scheduler}="none"
      ACTION=="add|change", KERNEL=="sd[a-z]*", ATTR{queue/rotational}=="0", ATTR{queue/scheduler}="mq-deadline"
      ACTION=="add|change", KERNEL=="sd[a-z]*", ATTR{queue/rotational}=="1", ATTR{queue/scheduler}="bfq"
    '';

    systemd.slices."user".sliceConfig.CPUWeight = 200;
    systemd.services.nix-daemon.serviceConfig = {
      CPUWeight = 50;
      IOWeight = 50;
    };
  })
  ];
}
