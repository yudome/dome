{ lib, pkgs, ... }:
let
  install = pkgs.writeShellApplication {
    name = "dome-install";
    runtimeInputs = [
      pkgs.jq
      pkgs.util-linux
    ];
    text = builtins.readFile ../../tools/dome-install.sh;
  };
in
{
  isoImage.squashfsCompression = "zstd -Xcompression-level 6";
  image.baseName = lib.mkForce "dome-installer";
  environment.systemPackages = [ install ];
  networking.hostName = "dome-installer";
  nix.settings.experimental-features = [
    "nix-command"
    "flakes"
  ];
}
