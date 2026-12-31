{ lib }:
let
  shape = "[A-Za-z_][A-Za-z0-9_+-]*(\\.[A-Za-z0-9_][A-Za-z0-9_+-]*)*";
  one =
    pkgs: name:
    let
      found = lib.attrByPath (lib.splitString "." name) null pkgs;
    in
    if !(builtins.isString name) || builtins.match shape name == null then
      throw "malta: ${builtins.toJSON name} is not a package name"
    else if !(lib.isDerivation found) then
      throw "malta: ${name} is not in the pinned nixpkgs"
    else
      found;
in
pkgs: names: map (one pkgs) names
