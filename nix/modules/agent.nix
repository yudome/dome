{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.dome;
in
{
  options.dome.agent = {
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

  config = lib.mkIf cfg.agent.enable {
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
    systemd.user.slices.dome-agents.sliceConfig = {
      CPUWeight = 50;
      IOWeight = 50;
      MemoryHigh = "75%";
    };
    environment.systemPackages = [
      pkgs.gh
      pkgs.tmux
      pkgs.nodejs
      pkgs.python3
    ];
    documentation.enable = lib.mkDefault false;
  };
}
