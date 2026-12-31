{
  nixpkgs ? "/etc/dome/malta/nixpkgs",
  system ? builtins.currentSystem,
}:
let
  root = /. + nixpkgs;
  pkgs = import root {
    inherit system;
    config = { };
    overlays = [ ];
  };
  nixos = import (root + "/nixos/lib/eval-config.nix") {
    inherit system;
    modules = [ ];
  };
in
pkgs.runCommand "malta-options" { nativeBuildInputs = [ pkgs.jq ]; } ''
  jq -r '
    def words: if type == "object" then (.text // "") else (. // "") end | tostring | gsub("[\u0000-\u001f\u007f]+"; " ");
    to_entries[] | [.key, (.value.type | words), "", "", (.value.description | words | .[:300])] | join("\t")
  ' ${nixos.config.system.build.manual.optionsJSON}/share/doc/nixos/options.json >$out
''
