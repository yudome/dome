{ pkgs, ... }:
{
  imports = [ ./shell.nix ];
  dome.agent.enable = true;
  dome.features.harnesses.codex.enable = true;
  environment.systemPackages = [
    pkgs.gcc
    pkgs.gnumake
  ];
}
