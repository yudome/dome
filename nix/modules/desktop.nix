{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.dome;
  desktop = cfg.desktop;
  daemon = if cfg.guest.enable then "${cfg.checkout}/target/bin/daemon/yudaemond" else "${cfg.packages.dome}/bin/yudaemond";
  tools = "/run/wrappers/bin:/etc/profiles/per-user/%u/bin:/run/current-system/sw/bin";
  hyprland = config.programs.hyprland.package;
  headers = lib.closePropagation ([ hyprland ] ++ hyprland.buildInputs);
  headerPath = lib.makeSearchPathOutput "dev" "lib/pkgconfig" headers + ":" + lib.makeSearchPathOutput "dev" "share/pkgconfig" headers;
  bundledPlugin =
    name:
    let
      src = ../../plugins + "/${name}";
      file = src + "/plugin.toml";
      manifest = lib.importTOML file;
    in
    lib.optional (builtins.pathExists file && manifest.kind == "hypr" && (manifest.build or "") == "make") {
      inherit name;
      path = hyprland.stdenv.mkDerivation {
        pname = "dome-${name}";
        inherit src;
        version = manifest.version;
        nativeBuildInputs = [ pkgs.pkg-config ];
        buildInputs = headers;
        dontConfigure = true;
        buildPhase = ''
          make OUT="$out"
        '';
        installPhase = ''
          ${lib.concatMapStringsSep "\n" (file: ''test -s "$out"/${lib.escapeShellArg file}'') manifest.provides}
          ln -s "$src" "$out/source"
        '';
      };
    };
  bundledPlugins = pkgs.linkFarm "dome-hypr-plugins" (
    lib.concatMap bundledPlugin (lib.attrNames (builtins.readDir ../../plugins))
  );
  policy = pkgs.runCommand "dome-polkit-actions" { } ''
    install -Dm644 ${../../system/systemd/system/org.yudae.policy} $out/share/polkit-1/actions/org.yudae.policy
    substituteInPlace $out/share/polkit-1/actions/org.yudae.policy --replace-fail @daemon@ ${cfg.packages.dome}/bin/yudaemond
  '';
  greeter = pkgs.writeShellScript "dome-greeter" ''
    printf '\033[2J\033[H\033[?25l'
    export HOME=/var/lib/greetd DOTFILES_REPO=${cfg.checkout} QS_GREETER_USER=${cfg.user}
    export DOME_SHELL=${cfg.packages.dome}/bin/dome-shell
    exec start-hyprland -- --config ${cfg.checkout}/system/lockscreen/hypr/greeter.lua >/var/lib/greetd/hyprland.log 2>&1
  '';
  session = pkgs.writeShellScript "dome-session" ''
    export DOTFILES_REPO=${cfg.checkout}
    ${lib.optionalString desktop.lockAtStart "export YUDAE_LOCK_AT_START=1"}
    exec ${cfg.checkout}/system/lockscreen/session "$HOME/.local/state/session.log" start-hyprland
  '';
in
{
  options.dome.desktop = {
    enable = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "The Dome graphical session.";
    };
    autologin = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Log the user in at boot. The session starts locked unless lockAtStart is off.";
    };
    lockAtStart = lib.mkOption {
      type = lib.types.bool;
      default = true;
    };
  };

  config = lib.mkMerge [
    {
      dome.catalog.desktop = {
        title = "Desktop";
        restart = "reboot";
      };
    }
    (lib.mkIf desktop.enable {
      programs.hyprland.enable = true;
      programs.zsh.enable = true;
      programs.dconf.enable = true;

      security = {
        polkit.enable = true;
        rtkit.enable = true;
        pam.services.login.failDelay.enable = lib.mkDefault true;
      };

      services = {
        pipewire = {
          enable = true;
          alsa.enable = true;
          pulse.enable = true;
        };
        dbus.implementation = "broker";
        accounts-daemon.enable = true;
        udisks2.enable = true;
        upower.enable = lib.mkDefault true;
        gvfs.enable = true;
        greetd = {
          enable = true;
          settings = {
            terminal.switch = false;
            default_session = {
              command = "${greeter}";
              user = "greeter";
            };
            initial_session = lib.mkIf desktop.autologin {
              command = "${session}";
              user = cfg.user;
            };
          };
        };
      };

      networking.networkmanager.enable = lib.mkDefault true;
      hardware.bluetooth.enable = lib.mkDefault true;

      xdg.portal = {
        enable = true;
        extraPortals = [ pkgs.xdg-desktop-portal-gtk ];
        configPackages = [ hyprland ];
      };

      fonts = {
        enableDefaultPackages = true;
        packages = [
          pkgs.nerd-fonts.googlesanscode
          pkgs.nerd-fonts.meslo-lg
          pkgs.dejavu_fonts
          pkgs.noto-fonts-color-emoji
        ];
      };

      users.users.greeter.extraGroups = [
        "video"
        "render"
        "input"
      ];
      systemd.tmpfiles.rules = [ "d /var/lib/greetd 0700 greeter greeter -" ];
      boot.kernel.sysctl."kernel.printk" = "1 4 1 7";
      environment.etc."security/faillock.conf".text = ''
        deny = 3
        unlock_time = 3
      '';
      security.polkit.extraConfig = ''
        polkit.addRule(function (action, subject) {
          if (action.id == "org.freedesktop.systemd1.manage-units" &&
            subject.user == "${cfg.user}" &&
            action.lookup("unit") == "greetd.service" &&
            action.lookup("verb") == "start") {
            return polkit.Result.YES;
          }
          if (subject.user == "greeter" &&
            (action.id == "org.freedesktop.login1.power-off" ||
             action.id == "org.freedesktop.login1.power-off-multiple-sessions" ||
             action.id == "org.freedesktop.login1.reboot" ||
             action.id == "org.freedesktop.login1.reboot-multiple-sessions")) {
            return polkit.Result.YES;
          }
        });
      '';

      systemd.user.services = {
        yudaemond = {
          description = "yudaemond shell backend";
          after = [ "default.target" ];
          wantedBy = [ "default.target" ];
          unitConfig.ConditionUser = cfg.user;
          environment = {
            PATH = lib.mkForce "%h/.local/bin:${tools}";
            PKG_CONFIG_PATH = headerPath;
            DOME_HYPRLAND = "${hyprland}";
            DOME_HYPR_PLUGINS = "${bundledPlugins}";
            YUDAE_LAUNCHER_INDEX = lib.mkIf (!cfg.guest.enable) "${cfg.packages.dome}/share/yudae/launcher-index.bin.gz";
            MALLOC_ARENA_MAX = "2";
            MALLOC_TRIM_THRESHOLD_ = "65536";
            XDG_SESSION_TYPE = "wayland";
            DOTFILES_REPO = cfg.checkout;
            DOME_SETTINGS = "%h/.config/dome/settings";
          };
          serviceConfig = {
            ExecStart = "${daemon} run";
            Restart = "always";
            RestartSec = 1;
            MemoryMax = "1G";
            LimitNOFILE = 65536;
            Nice = 5;
            KillMode = "process";
          };
        };
        yudae-plugins = {
          description = "Reload plugins for the configured Hyprland";
          after = [
            "default.target"
            "yudaemond.service"
          ];
          wantedBy = [ "default.target" ];
          unitConfig.ConditionUser = cfg.user;
          restartTriggers = [ hyprland bundledPlugins ];
          serviceConfig = {
            Type = "oneshot";
            ExecStart = "-${daemon} plugin reload";
          };
        };
      };

      systemd.services = {
        yudae-fsd = {
          description = "yudae filesystem helper";
          requires = [ "yudae-fsd.socket" ];
          after = [ "yudae-fsd.socket" ];
          environment.YUDAE_FSD_SOCKET = "/run/yudae/fsd.sock";
          path = [
            config.nix.package
            pkgs.flatpak
          ];
          serviceConfig = {
            ExecStart = "${cfg.packages.dome}/bin/yudaemond fsd";
            Restart = "on-failure";
            RestartSec = 1;
            NoNewPrivileges = true;
            RestrictAddressFamilies = [ "AF_UNIX" ];
            MemoryMax = "1G";
            LimitNOFILE = 65536;
          };
        };
        dome-seat = {
          description = "Dome seat helper";
          requires = [ "dome-seat.socket" ];
          after = [ "dome-seat.socket" ];
          path = [ pkgs.util-linux ];
          serviceConfig = {
            ExecStart = "${cfg.packages.dome}/bin/yudaemond seat";
            Restart = "on-failure";
            RestartSec = 1;
            NoNewPrivileges = true;
            PrivateNetwork = true;
            ProtectSystem = "strict";
            ReadWritePaths = [ "/run/dome" ];
            InaccessiblePaths = [
              "/home"
              "/root"
            ];
            MemoryMax = "1G";
            LimitNOFILE = 1024;
          };
        };
      };
      systemd.sockets = {
        yudae-fsd = {
          description = "yudae filesystem helper socket";
          wantedBy = [ "sockets.target" ];
          listenStreams = [ "/run/yudae/fsd.sock" ];
          socketConfig = {
            SocketMode = "0666";
            DirectoryMode = "0755";
            RemoveOnStop = true;
          };
        };
        dome-seat = {
          description = "Dome seat helper socket";
          wantedBy = [ "sockets.target" ];
          listenStreams = [ "/run/dome/seat.sock" ];
          socketConfig = {
            SocketMode = "0600";
            SocketUser = cfg.user;
            DirectoryMode = "0755";
            RemoveOnStop = true;
          };
        };
      };

      environment.pathsToLink = [
        "/libexec"
        "/share/wayland-sessions"
      ];
      environment.systemPackages = [
        policy
        pkgs.polkit_gnome
        pkgs.ghostty
        pkgs.foot
        pkgs.nautilus
        pkgs.adwaita-icon-theme
        pkgs.hicolor-icon-theme
        pkgs.sound-theme-freedesktop
        pkgs.shared-mime-info
        pkgs.xdg-user-dirs
        pkgs.xdg-utils
        pkgs.cliphist
        pkgs.wl-clipboard
        pkgs.grim
        pkgs.wf-recorder
        pkgs.wtype
        pkgs.ffmpeg
        pkgs.vips
        pkgs.luajit
        pkgs.pulseaudio
        pkgs.tesseract
        pkgs.fontconfig
        pkgs.gnumake
        pkgs.gcc
        pkgs.pkg-config
        pkgs.sqlite
        pkgs.poppler-utils
        cfg.packages.oculus
      ];
    })
  ];
}
