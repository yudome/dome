{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.dome;
  top = config.system.build.toplevel;
  kernel = "${config.boot.kernelPackages.kernel}/${config.system.boot.loader.kernelFile}";
  initrd = "${config.system.build.initialRamdisk}/${config.system.boot.loader.initrdFile}";
  repo = "/home/${cfg.user}/dotfiles";
  fallback = pkgs.runCommand "dome-guest-repo" { } ''
    mkdir -p $out/target/bin/{daemon,assets}
    ln -s ${cfg.packages.source}/share/dome/* $out/
    ln -s ${cfg.packages.dome}/bin/yudaemond $out/target/bin/daemon/
    ln -s ${cfg.packages.dome}/share/yudae/launcher-index.bin.gz $out/target/bin/assets/
    ${lib.optionalString cfg.desktop.enable ''
      mkdir -p $out/target/bin/desktop/shell
      ln -s ${cfg.packages.dome}/bin/dome-shell $out/target/bin/desktop/shell/
    ''}
  '';
in
{
  options.dome.guest = {
    enable = lib.mkEnableOption "running as a Dome VM guest";
    disk = lib.mkOption {
      type = lib.types.either lib.types.path lib.types.str;
      description = "The qcow2 file the guest starts from.";
    };
    image = lib.mkOption {
      type = lib.types.package;
      readOnly = true;
      description = "The image folder yudae boots: golden.qcow2 with vmlinuz, initrd and cmdline next to it.";
    };
  };

  config = lib.mkIf cfg.guest.enable {
    dome.checkout = repo;
    dome.guest.image =
      pkgs.runCommand "dome-${cfg.edition}-image"
        {
          passthru = { inherit top; };
        }
        ''
          mkdir -p $out
          ln -s ${cfg.guest.disk} $out/golden.qcow2
          ln -s ${kernel} $out/vmlinuz
          ln -s ${initrd} $out/initrd
          echo "init=${top}/init ${toString config.boot.kernelParams}" > $out/cmdline
          echo ${
            lib.escapeShellArg (
              builtins.toJSON {
                version = 1;
                edition = cfg.edition;
                boot = "direct";
                system = "${top}";
                kernel = config.boot.kernelPackages.kernel.version;
                nixos = config.system.nixos.version;
              }
            )
          } > $out/manifest.json
        '';

    boot = {
      initrd.availableKernelModules = [
        "virtio_pci"
        "virtio_blk"
        "virtio_net"
        "virtiofs"
      ];
      initrd.kernelModules = [ "virtio_gpu" ];
      kernelModules = [ "vmw_vsock_virtio_transport" ];
      kernelParams = [
        "console=tty0"
        "console=ttyS0,115200"
        "net.ifnames=0"
      ];
      loader.timeout = lib.mkForce 0;
      growPartition = false;
    };
    dome.performance.kernel = lib.mkDefault "stock";

    fileSystems = {
      ${repo} = {
        device = "dotfiles";
        fsType = "virtiofs";
        options = [
          "ro"
          "nofail"
        ];
      };
    };

    security.sudo.wheelNeedsPassword = false;
    users.users.${cfg.user} = {
      uid = 1000;
      initialHashedPassword = "";
      extraGroups = [ "systemd-journal" ];
    };
    networking.networkmanager.enable = lib.mkForce false;
    hardware.bluetooth.enable = false;
    services.upower.enable = false;
    services.resolved.enable = true;
    services.tailscale.enable = true;
    systemd.services.tailscaled.wantedBy = lib.mkForce [ ];
    systemd.packages = [ pkgs.hyprpolkitagent ];
    documentation.enable = false;
    dome.desktop.lockAtStart = false;

    systemd.services = {
      yudae-shares = {
        description = "yudae host shares";
        wantedBy = [ "multi-user.target" ];
        before = [
          "yudae-agent.service"
          "greetd.service"
        ];
        after = [ "local-fs.target" ];
        path = [
          pkgs.util-linux
          pkgs.coreutils
        ];
        serviceConfig = {
          Type = "oneshot";
          RemainAfterExit = true;
        };
        script = ''
          [ -x ${repo}/target/bin/daemon/yudaemond ] || mount --bind ${fallback} ${repo}
          ${builtins.readFile ../../vm/guest/yudae-shares}
        '';
      };
      yudae-agent = {
        description = "yudaemond guest agent";
        wantedBy = [ "multi-user.target" ];
        after = [ "yudae-shares.service" ];
        environment = {
          HOME = "/home/${cfg.user}";
          XDG_RUNTIME_DIR = "/run/user/1000";
          DOTFILES_REPO = repo;
          PATH = lib.mkForce "/run/wrappers/bin:/etc/profiles/per-user/${cfg.user}/bin:/run/current-system/sw/bin";
        };
        serviceConfig = {
          User = cfg.user;
          ImportCredential = "dome-vm-key";
          ExecStart = "${pkgs.runtimeShell} -c 'exec ${repo}/target/bin/daemon/yudaemond agent'";
          StandardOutput = "journal+console";
          StandardError = "journal+console";
          Restart = "on-failure";
          RestartSec = 2;
        };
      };
      greetd = lib.mkIf cfg.desktop.enable { after = [ "yudae-shares.service" ]; };
    };
    systemd.user.services = lib.mkIf cfg.desktop.enable { yudaemond.environment.DOME_SETTINGS = lib.mkForce ""; };

    environment.sessionVariables.MESA_GL_VERSION_OVERRIDE = "4.3";
    environment.systemPackages = [
      pkgs.foot
      pkgs.tmux
      pkgs.python3
      pkgs.ydotool
      pkgs.usbutils
      pkgs.podman
      pkgs.vulkan-tools
    ];
    system.extraDependencies = cfg.packages.source.runtime;
  };
}
