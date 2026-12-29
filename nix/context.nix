{ self, pkgs, lib }:
let
  system = pkgs.stdenv.hostPlatform.system;
  toolchains = import ./toolchains.nix { inherit pkgs lib; };
  sources = import ./sources.nix { inherit pkgs lib; };
  launcher = import ./launcher.nix { inherit pkgs lib self system toolchains; };
in
{
  inherit pkgs lib self system toolchains sources launcher;
}
