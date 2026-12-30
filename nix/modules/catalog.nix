{
  config,
  lib,
  options,
  ...
}:
let
  cfg = config.dome;
  leaf =
    key:
    let
      path = lib.splitString "." key;
      found = lib.attrByPath path null options.dome;
    in
    if found == null then
      throw "dome.catalog.\"${key}\" names no option"
    else if lib.isOption found then
      path
    else
      path ++ [ "enable" ];
  valueOf = key: lib.getAttrFromPath (leaf key) cfg;
  optionOf = key: lib.getAttrFromPath (leaf key) options.dome;
  on = key: valueOf key != false;
  entry = key: meta: {
    inherit key;
    inherit (meta)
      title
      requires
      restart
      blocked
      ;
    description = (optionOf key).description or "";
    type = if (optionOf key).type.name == "bool" then "bool" else "choice";
    values = (optionOf key).type.functor.payload.values or [ ];
    default = (optionOf key).default;
    value = valueOf key;
    chosen = cfg.malta.chosen ? ${key};
    overridden = cfg.malta.chosen ? ${key} && !(valueOf key == cfg.malta.chosen.${key});
  };
in
{
  options.dome.catalog = lib.mkOption {
    internal = true;
    default = { };
    description = "The switches people can turn, named by their option path under dome. Each module adds its own.";
    type = lib.types.attrsOf (
      lib.types.submodule {
        options = {
          title = lib.mkOption { type = lib.types.str; };
          requires = lib.mkOption {
            type = lib.types.listOf lib.types.str;
            default = [ ];
          };
          restart = lib.mkOption {
            type = lib.types.enum [
              "none"
              "session"
              "reboot"
            ];
            default = "none";
          };
          blocked = lib.mkOption {
            type = lib.types.nullOr lib.types.str;
            default = null;
            description = "Why this machine cannot use the switch.";
          };
          overridden = lib.mkOption {
            type = lib.types.bool;
            default = false;
          };
        };
      }
    );
  };

  config = {
    assertions = lib.concatLists (
      lib.mapAttrsToList (
        key: meta:
        map (need: {
          assertion = on key -> on need;
          message = "dome.${key} needs dome.${need}";
        }) meta.requires
        ++ [
          {
            assertion = on key -> meta.blocked == null;
            message = "dome.${key} cannot be on here: ${toString meta.blocked}";
          }
        ]
      ) cfg.catalog
    );
    environment.etc."dome/malta/catalog.json".text = builtins.toJSON {
      version = 1;
      inherit (cfg) edition;
      features = lib.mapAttrsToList entry cfg.catalog;
    };
  };
}
