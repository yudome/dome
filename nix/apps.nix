{ pkgs, lib, launcher, ... }:
let
  mkApp = name: {
    type = "app";
    program = "${launcher.launcherPkg}/bin/${name}";
  };
in
(lib.mapAttrs (name: _: mkApp name) launcher.commands) // {
  default = mkApp "dome";
}
