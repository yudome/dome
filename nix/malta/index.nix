{
  nixpkgs ? "/etc/dome/malta/nixpkgs",
  system ? builtins.currentSystem,
}:
let
  root = /. + nixpkgs;
  pkgs = import root {
    inherit system;
    config = import (root + "/pkgs/top-level/packages-config.nix");
    overlays = [ ];
  };
  try =
    fallback: value:
    let
      r = builtins.tryEval (builtins.deepSeq value value);
    in
    if r.success then r.value else fallback;
  text = value: if builtins.isString value then value else "";
  licence =
    l:
    if builtins.isList l then
      builtins.concatStringsSep ", " (map licence l)
    else if builtins.isAttrs l then
      if l ? licenses then
        builtins.concatStringsSep " ${l.operator or "OR"} " (map licence l.licenses)
      else
        l.spdxId or l.shortName or l.fullName or ""
    else
      text l;
  flag = meta: name: if try false (meta.${name} or false == true) then "${name} " else "";
  row =
    name: p:
    let
      meta = p.meta or { };
      flags = flag meta "unfree" + flag meta "broken" + flag meta "insecure";
    in
    [
      name
      (try "" (text (p.version or "")))
      (try "" (licence (meta.license or "")))
      (if flags == "" then "" else flags + try "" (pkgs.lib.getName p))
      (try "" (text (meta.description or "")))
    ];
  walk =
    prefix: set:
    builtins.concatMap (
      name:
      let
        found = builtins.tryEval set.${name};
        value = found.value;
        kind = builtins.tryEval (
          if !(found.success && builtins.isAttrs value) then
            "other"
          else if value.type or "" == "derivation" then
            "package"
          else if value.recurseForDerivations or false == true then
            "set"
          else
            "other"
        );
      in
      if !kind.success || kind.value == "other" then
        [ ]
      else if kind.value == "package" then
        try [ ] [ (row (prefix + name) value) ]
      else
        walk "${prefix}${name}." value
    ) (builtins.attrNames set);
in
{
  rows = walk "" pkgs;
}
