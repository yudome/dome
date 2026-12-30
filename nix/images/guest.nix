{ config, modulesPath, ... }:
{
  imports = [ "${modulesPath}/virtualisation/disk-image.nix" ];
  dome.guest = {
    enable = true;
    disk = "${config.system.build.image}/${config.image.filePath}";
  };
  image = {
    format = "qcow2";
    efiSupport = false;
  };
  virtualisation.diskSize = 32 * 1024;
}
