{
  manifest,
  nixpkgs ? ./nixpkgs,
  resolve ? ./resolve.nix,
  system ? builtins.currentSystem,
}:
let
  pkgs = import nixpkgs {
    inherit system;
    config = { };
    overlays = [ ];
  };
  inherit (pkgs) lib;
  packages = import resolve { inherit lib; };
  wanted = builtins.fromJSON (builtins.readFile manifest);
in
if wanted.version != 1 then
  throw "malta: manifest version ${toString wanted.version} is newer than this Dome"
else
  pkgs.buildEnv {
    name = "malta-env";
    paths = packages pkgs wanted.packages ++ [ (pkgs.writeTextDir "share/malta/manifest.json" (builtins.toJSON wanted)) ];
    pathsToLink = [
      "/bin"
      "/share"
      "/lib"
      "/etc"
    ];
  }
