{ lib, ... }:
{
  dome = {
    edition = "dome";
    desktop.enable = lib.mkDefault true;
    malta.enable = lib.mkDefault true;
    development.enable = lib.mkDefault true;
    virtualization.enable = lib.mkDefault true;
    features.flatpak.enable = lib.mkDefault true;
  };
}
