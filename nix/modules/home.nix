{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.dome;
  repo = cfg.checkout;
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
in
{
  config = {
    home-manager = {
      useGlobalPkgs = true;
      useUserPackages = true;
      backupFileExtension = "before-dome";
      users.${cfg.user} =
        { config, lib, ... }:
        let
          link = path: { source = config.lib.file.mkOutOfStoreSymlink "${repo}/${path}"; };
        in
        lib.mkMerge [
        {
          home.stateVersion = lib.mkDefault "27.05";
          systemd.user = {
            services.agentd = {
              Unit = {
                Description = "Lupa agent";
                Requires = [ "agentd.socket" ];
              };
              Service = {
                ExecStart = "${cfg.packages.dome}/bin/agentd";
                EnvironmentFile = "-%h/.config/dome/keys.env";
              };
            };
            sockets.agentd = {
              Unit.Description = "Lupa agent socket";
              Socket = {
                ListenStream = "%t/dome/agent.sock";
                SocketMode = "0600";
                DirectoryMode = "0700";
              };
              Install.WantedBy = [ "sockets.target" ];
            };
          };
        }
        (lib.mkIf cfg.desktop.enable {
          xdg.configFile = lib.genAttrs linked (name: link "config/${name}");
          xdg.dataFile = {
            "applications/dome.desktop" = link "config/applications/dome.desktop";
            "applications/hyprland-mimeapps.list" = link "config/hyprland-mimeapps.list";
            "dbus-1/services/org.kde.kded6.service" = link "system/systemd/user/org.kde.kded6.service";
            "icons/hicolor/512x512/apps/dome.png" = link "apps/dome/icons/dome.png";
            "icons/hicolor/scalable/apps/opencode.svg" = link "desktop/shell/assets/providers/opencode.svg";
            "icons/hicolor/scalable/apps/claude.svg" = link "desktop/shell/assets/providers/claude.svg";
            "icons/hicolor/scalable/apps/codex.svg" = link "desktop/shell/assets/providers/codex.svg";
            "icons/hicolor/256x256/apps/opencode.png" = link "desktop/shell/assets/providers/opencode-logo.png";
          };
          home.activation.domeState = lib.hm.dag.entryAfter [ "writeBoundary" ] ''
            seed() {
              [ -e "$2" ] || [ -L "$2" ] || run install -Dm644 "$1" "$2"
            }
            from=${cfg.packages.source}/share/dome
            for name in ${lib.escapeShellArgs seeded}; do
              seed "$from/config/$name" "$HOME/.config/$name"
            done
            for file in "$from"/settings/*; do
              seed "$file" "$HOME/.config/dome/settings/''${file##*/}"
            done
          '';
        })
        ];
    };
  };
}
