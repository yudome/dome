{ config, lib, ... }:
let
  cfg = config.dome.hardware;
in
{
  options.dome.hardware.nvidia = {
    enable = lib.mkEnableOption "the NVIDIA driver";
    open = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "The open kernel module, for Turing and newer.";
    };
  };

  config = lib.mkIf cfg.nvidia.enable {
    services.xserver.videoDrivers = [ "nvidia" ];
    hardware.nvidia = {
      inherit (cfg.nvidia) open;
      modesetting.enable = true;
      powerManagement.enable = true;
      nvidiaSettings = false;
    };
    hardware.graphics.enable32Bit = true;
    dome.unfree = [
      "nvidia-x11"
      "nvidia-kernel-modules"
    ];
  };
}
