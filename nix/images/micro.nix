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
  fileSystems."/nix/.ro-store" = {
    device = lib.mkForce "/dev/vda";
    options = lib.mkForce [ "threads=multi" ];
  };
  fileSystems."/".options = [ "size=50%" ];
}
