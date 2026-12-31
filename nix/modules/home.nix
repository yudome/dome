{ config, lib, pkgs, ... }:
let
  cfg = config.dome;
  source = "${cfg.packages.source}/share/dome";
  link = path: {
    source = "${cfg.checkout}/${path}";
    followSymlinks = false;
  };
  home = config.hjem.users.${cfg.user};
  targets = map (file: file.target) (lib.filter (file: file.enable) (lib.attrValues home.xdg.config.files ++ lib.attrValues home.xdg.data.files));
  linked = [
    "alacritty"
    "fontconfig/fonts.conf"
    "foot"
    "ghostty"
    "hypr"
    "lazygit"
    "wireplumber"
    "xdg-desktop-portal"
    "zsh"
  ];
  seeded = [
    "kactivitymanagerdrc"
    "kdeglobals"
    "ktimezonedrc"
    "user-dirs.dirs"
    "user-dirs.locale"
    "gtk-3.0/settings.ini"
    "gtk-4.0/settings.ini"
    "git/ignore"
    ".claude/settings.json"
  ];
  seed = from: to: "C %h/.config/${to} :0644 ${cfg.user} ${config.users.users.${cfg.user}.group} - ${source}/${from}";
in
{
  config = lib.mkMerge [
    {
      hjem.users.${cfg.user} = { };
      hjem.linkerOptions.prefix = ".before-dome-";
      systemd.targets.hjem.before = [ "systemd-user-sessions.service" ];
      systemd.user.services.agentd = {
        description = "Lupa agent";
        requires = [ "agentd.socket" ];
        unitConfig.ConditionUser = cfg.user;
        enableDefaultPath = false;
        serviceConfig = {
          ExecStart = "${cfg.packages.dome}/bin/agentd";
          EnvironmentFile = "-%h/.config/dome/keys.env";
        };
      };
      systemd.user.sockets.agentd = {
        description = "Lupa agent socket";
        wantedBy = [ "sockets.target" ];
        unitConfig.ConditionUser = cfg.user;
        listenStreams = [ "%t/dome/agent.sock" ];
        socketConfig = {
          SocketMode = "0600";
          DirectoryMode = "0700";
        };
      };
    }
    (lib.mkIf cfg.desktop.enable {
      hjem.users.${cfg.user}.xdg = {
        config.files = lib.genAttrs linked (name: link "config/${name}");
        data.files = {
          "yudae/lupa-cursors".source = pkgs.runCommand "lupa-cursors" { } ''
            ${pkgs.python3}/bin/python3 ${../../tools/lupa_cursors.py} $out ${pkgs.bibata-cursors}/share/icons
          '';
          "applications/hyprland-mimeapps.list" = link "config/hyprland-mimeapps.list";
          "dbus-1/services/org.kde.kded6.service" = link "system/systemd/user/org.kde.kded6.service";
        };
      };
      systemd.services."hjem-activate@".preStart = ''
        for path in ${lib.escapeShellArgs targets}; do
          if [ -e "$path" ] && [ ! -L "$path" ]; then
            mv --backup=numbered -T "$path" "$path.before-dome"
          fi
        done
      '';
      systemd.user.tmpfiles.users.${cfg.user}.rules =
        map (name: seed "config/${name}" name) seeded
        ++ map (name: seed "settings/${name}" "dome/settings/${name}") (
          lib.attrNames (builtins.readDir ../../settings)
        );
    })
  ];
}
