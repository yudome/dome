{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.dome;
  agents = cfg.agent.accounts;
  admins = lib.concatMap (group: config.users.groups.${group}.members or [ ]) [
    "wheel"
    "docker"
    "libvirtd"
    "disk"
    "podman"
    "incus-admin"
  ];
  trusted = config.nix.settings.trusted-users or [ ];
  risky = lib.filter (
    name:
    name == "root"
    || name == cfg.user
    || lib.elem name admins
    || lib.any (entry: lib.elem entry trusted) [
      name
      "*"
      "@users"
    ]
  ) agents;
in
{
  options.dome.agent = {
    accounts = lib.mkOption {
      type = lib.types.listOf (lib.types.strMatching "[a-z_][a-z0-9_-]*");
      default = [ ];
      example = [ "helper" ];
      description = "Accounts for agents. They have their own home, sandboxes and VMs, and can plan a system change with Malta but not activate one.";
    };
    enable = lib.mkEnableOption "the headless agent profile";
    workspace = lib.mkOption {
      type = lib.types.str;
      default = "/var/lib/dome/workspace";
      description = "Where agent checkouts persist.";
    };
    authorizedKeys = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
    };
  };

  config = lib.mkMerge [
    {
      users.users = lib.genAttrs agents (_: {
        isNormalUser = true;
        linger = true;
        extraGroups = lib.optional cfg.virtualization.enable "kvm";
      });
      assertions = [
        {
          assertion = risky == [ ];
          message = "dome.agent.accounts: ${toString risky} could activate a system; use an account that is not an administrator or a trusted Nix user";
        }
      ];
    }
    (lib.mkIf cfg.agent.enable {
      users.users.${cfg.user} = {
        linger = true;
        openssh.authorizedKeys.keys = cfg.agent.authorizedKeys;
      };
      services.openssh = {
        enable = true;
        settings = {
          PasswordAuthentication = false;
          KbdInteractiveAuthentication = false;
          PermitRootLogin = "no";
        };
      };
      systemd.tmpfiles.rules = [ "d ${cfg.agent.workspace} 0750 ${cfg.user} users -" ];
      environment.systemPackages = [
        pkgs.gh
        pkgs.tmux
        pkgs.nodejs
        pkgs.python3
      ];
      documentation.enable = lib.mkDefault false;
    })
  ];
}
