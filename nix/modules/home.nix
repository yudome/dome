{ config, lib, ... }:
let
  cfg = config.dome;
  source = "${cfg.packages.source}/share/dome";
  link = path: {
    source = "${cfg.checkout}/${path}";
    followSymlinks = false;
  };
  home = config.hjem.users.${cfg.user};
  targets = lib.mapAttrsToList (_: file: file.target) (home.xdg.config.files // home.xdg.data.files);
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
        data.files = lib.mapAttrs (_: link) {
          "applications/dome.desktop" = "config/applications/dome.desktop";
          "applications/hyprland-mimeapps.list" = "config/hyprland-mimeapps.list";
          "dbus-1/services/org.kde.kded6.service" = "system/systemd/user/org.kde.kded6.service";
          "icons/hicolor/512x512/apps/dome.png" = "apps/dome/icons/dome.png";
          "icons/hicolor/scalable/apps/opencode.svg" = "desktop/shell/assets/providers/opencode.svg";
          "icons/hicolor/scalable/apps/claude.svg" = "desktop/shell/assets/providers/claude.svg";
          "icons/hicolor/scalable/apps/codex.svg" = "desktop/shell/assets/providers/codex.svg";
          "icons/hicolor/256x256/apps/opencode.png" = "desktop/shell/assets/providers/opencode-logo.png";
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
