{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.dome;
  runtime = {
    DOME_QEMU = "${pkgs.qemu_kvm}/bin/qemu-system-x86_64";
    DOME_VIRTIOFSD = "${pkgs.virtiofsd}/bin/virtiofsd";
    DOME_PASST = "${pkgs.passt}/bin/passt";
    DOME_DNSMASQ = "${pkgs.dnsmasq}/bin/dnsmasq";
    DOME_VIRGL = "${pkgs.virglrenderer}/libexec/virgl_render_server";
    DOME_KWIN = "${pkgs.kdePackages.kwin}/bin/kwin_wayland";
  };
in
{
  options.dome.virtualization.enable = lib.mkOption {
    type = lib.types.bool;
    default = false;
    description = "Virtual machines and desktop sandboxes. Nothing runs until one is started.";
  };

  config = lib.mkMerge [
    { dome.catalog.virtualization.title = "Virtual machines"; }
    (lib.mkIf cfg.virtualization.enable {
      boot.kernelModules = [
        "kvm-intel"
        "kvm-amd"
        "vhost_vsock"
        "snd-aloop"
      ];
      boot.extraModprobeConfig = "options kvm_intel nested=1";
      users.users.${cfg.user}.extraGroups = [ "kvm" ];
      systemd.user.services = lib.mkIf cfg.desktop.enable { dome.environment = runtime; };
      environment.systemPackages = [
        pkgs.qemu_kvm
        pkgs.virtiofsd
        pkgs.passt
        pkgs.dnsmasq
        pkgs.nftables
        pkgs.iproute2
        pkgs.bubblewrap
        pkgs.alsa-utils
      ];
      environment.sessionVariables = runtime;
    })
  ];
}
