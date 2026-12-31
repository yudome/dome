{
  config,
  lib,
  modulesPath,
  pkgs,
  ...
}:
let
  store = pkgs.runCommand "dome-store.qcow2" { nativeBuildInputs = [ pkgs.qemu-utils ]; } ''
    qemu-img convert -f raw -O qcow2 ${config.system.build.squashfsStore} $out
  '';
in
{
  imports = [ "${modulesPath}/installer/netboot/netboot.nix" ];
  dome.guest = {
    enable = true;
    disk = store;
  };
  netboot.squashfsCompression = "zstd -Xcompression-level 3";
  boot.initrd.availableKernelModules = [
    "squashfs"
    "overlay"
    "virtio_blk"
    "virtio_pci"
  ];
  boot.initrd.kernelModules = [
    "squashfs"
    "virtio_blk"
  ];
  fileSystems."/nix/.ro-store" = lib.mkOverride 30 {
    fsType = "squashfs";
    device = "/dev/vda";
    options = [ "threads=multi" ];
    neededForBoot = true;
  };
  fileSystems."/" = lib.mkOverride 30 {
    fsType = "tmpfs";
    options = [
      "mode=0755"
      "size=50%"
    ];
  };
}
