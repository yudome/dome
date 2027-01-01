{ pkgs, lib, launcher, sources, toolchains, ... }:
let
  isLinux = pkgs.stdenv.hostPlatform.isLinux;
  inherit (launcher) launcherPkg;
  desktopRust = [ ../third-party/desktop ../third-party/agent/members.bzl ../desktop/kit ];

  mkPackage =
    {
      name,
      files,
      targets,
      install,
    }:
    pkgs.stdenv.mkDerivation {
      pname = "dome-${name}";
      version = "0.1.0";
      src = lib.fileset.toSource {
        root = ../.;
        fileset = lib.fileset.unions ([ ../.buckconfig ../BUCK ../build ] ++ files);
      };
      nativeBuildInputs = [
        pkgs.coreutils
        pkgs.bash
        pkgs.gnutar
        pkgs.gzip
        pkgs.xz
        pkgs.zstd
        pkgs.git
        pkgs.python3
      ];
      dontConfigure = true;
      dontFixup = true;
      dontStrip = true;
      dontPatchELF = true;
      buildPhase = ''
        runHook preBuild
        export HOME=$NIX_BUILD_TOP/home
        export XDG_CACHE_HOME=$NIX_BUILD_TOP/cache
        export XDG_CONFIG_HOME=$NIX_BUILD_TOP/config
        export XDG_RUNTIME_DIR=$NIX_BUILD_TOP/run
        export TMPDIR=$NIX_BUILD_TOP/tmp
        mkdir -p "$HOME" "$XDG_CACHE_HOME" "$XDG_CONFIG_HOME" "$XDG_RUNTIME_DIR" "$TMPDIR"
        export DOME_WORKSPACE=$PWD
        export DOME_NO_RUST_STATE=1
        export DOME_NIX_DOWNLOADS=${sources.downloads}
        jobs="''${NIX_BUILD_CORES:-4}"
        [ "$jobs" -gt 0 ] || jobs=4
        log=$NIX_BUILD_TOP/build.log
        rc=0
        env -i \
          HOME="$HOME" \
          XDG_CACHE_HOME="$XDG_CACHE_HOME" \
          XDG_CONFIG_HOME="$XDG_CONFIG_HOME" \
          XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR" \
          TMPDIR="$TMPDIR" TMP="$TMPDIR" TEMP="$TMPDIR" TEMPDIR="$TMPDIR" \
          SOURCE_DATE_EPOCH="''${SOURCE_DATE_EPOCH:-}" \
          ZERO_AR_DATE=1 \
          PATH=/usr/bin:/bin:/usr/sbin:/sbin \
          DOME_WORKSPACE="$PWD" \
          DOME_NO_RUST_STATE=1 \
          DOME_NIX_DOWNLOADS=${sources.downloads} \
          ${launcherPkg}/bin/dome build --release --standalone --jobs "$jobs" ${
            lib.concatStringsSep " " targets
          } >"$log" 2>&1 || rc=$?
        cat "$log"
        if [ "$rc" -ne 0 ]; then
          exit "$rc"
        fi
        runHook postBuild
      '';
      installPhase = ''
        mkdir -p $out
        ${install}
      '';
    };

  daemon = mkPackage {
    name = "daemon";
    files = [ ../daemon/BUCK ../daemon/src ../tools ../assets/BUCK ];
    targets = [ "//daemon:yudaemond" "//tools:yudae-clock.so" "//assets:launcher-index" ];
    install = ''
      mkdir -p $out/bin $out/lib/yudae $out/share/yudae
      ln -s yudaemond $out/bin/yudae
      install -m 755 target/bin/tools/yudae-clock.so $out/lib/yudae/yudae-clock.so
      install -m 644 target/bin/assets/launcher-index.bin.gz $out/share/yudae/launcher-index.bin.gz
      install -m 755 target/bin/daemon/yudaemond $out/bin/yudaemond
    '';
  };

  shell = mkPackage {
    name = "shell";
    files = desktopRust ++ [ ../desktop/run ../desktop/shell ../desktop/source ];
    targets = [ "//desktop/shell:shell" ];
    install = ''
      mkdir -p $out/bin
      install -m 755 target/bin/desktop/shell/dome-shell $out/bin/dome-shell
    '';
  };

  lupa = mkPackage {
    name = "lupa";
    files = [ ../daemon/agent ../third-party/agent ../third-party/desktop/members.bzl ];
    targets = [
      "//daemon/agent/crates/agentd:agentd"
      "//daemon/agent/crates/lupa:lupa-bin"
      "//daemon/agent/crates/voice:dome-speech"
      "//daemon/agent/crates/remote:dome-remote"
    ];
    install = ''
      mkdir -p $out/bin
      install -m 755 target/bin/daemon/agent/crates/agentd/agentd $out/bin/agentd
      install -m 755 target/bin/daemon/agent/crates/lupa/lupa $out/bin/lupa
      install -m 755 target/bin/daemon/agent/crates/voice/dome-speech $out/bin/dome-speech
      install -m 755 target/bin/daemon/agent/crates/remote/dome-remote $out/bin/dome-remote
    '';
  };

  oculus = mkPackage {
    name = "oculus";
    files = [ ../apps/oculus ../assets/icons/oculus.svg ];
    targets = [ "//apps/oculus:oculus" ];
    install = ''
      mkdir -p $out/bin
      install -m 755 target/bin/apps/oculus/oculus $out/bin/oculus
      install -Dm644 apps/oculus/assets/oculus.desktop $out/share/applications/oculus.desktop
      install -Dm644 assets/icons/oculus.svg $out/share/icons/hicolor/scalable/apps/oculus.svg
    '';
  };

  malta = mkPackage {
    name = "malta";
    files = [ ../apps/malta ];
    targets = [ "//apps/malta:mt" ];
    install = ''
      mkdir -p $out/bin
      install -m 755 target/bin/apps/malta/mt $out/bin/mt
      ln -s mt $out/bin/malta
    '';
  };

  headless = pkgs.symlinkJoin {
    name = "dome-headless";
    paths = [ daemon lupa ];
  };

  dome = pkgs.symlinkJoin {
    name = "dome-desktop";
    paths = [ headless shell dome-app ];
  };

  dome-app = mkPackage {
    name = "dome-app";
    files = desktopRust ++ [
      ../apps/dome
      ../daemon/agent/crates/client
      ../daemon/agent/crates/core
      ../daemon/agent/crates/memory
      ../daemon/agent/crates/remote
    ] ++ lib.optionals isLinux [
      ../config/applications/dome.desktop
      ../desktop/shell/assets/providers
    ];
    targets = [ (if isLinux then "//apps/dome:dome-app" else "//apps/dome:bundle") ];
    install =
      if isLinux then
        ''
          mkdir -p $out/bin
          install -m 755 target/bin/apps/dome/dome-app $out/bin/dome-app
          install -Dm644 config/applications/dome.desktop $out/share/applications/dome.desktop
          install -Dm644 apps/dome/icons/dome.png $out/share/icons/hicolor/512x512/apps/dome.png
          for icon in opencode claude codex; do
            install -Dm644 desktop/shell/assets/providers/$icon.svg $out/share/icons/hicolor/scalable/apps/$icon.svg
          done
          install -Dm644 desktop/shell/assets/providers/opencode-logo.png $out/share/icons/hicolor/256x256/apps/opencode.png
        ''
      else
        ''
          mkdir -p $out/Applications
          cp -RL target/bin/apps/dome/Dome.app $out/Applications/Dome.app
        '';
  };

  tree = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../apps/dome/icons/dome.png
      ../assets/icons
      ../config
      ../desktop/shell/Cargo.toml
      ../desktop/shell/assets
      ../plugins
      ../settings
      ../system
      ../templates
      ../vm
    ];
  };

  source = pkgs.runCommand "dome-source" { passthru.runtime = launcher.nativeLibs; } ''
    mkdir -p $out/share/dome
    cp -r ${tree}/. $out/share/dome/
    chmod -R u+w $out/share/dome
    patchShebangs $out/share/dome/vm $out/share/dome/system
  '';

  packages =
    (if isLinux then
      {
        inherit daemon shell lupa oculus malta dome headless dome-app source;
        nativelink = toolchains.nativelink;
        default = dome;
      }
    else
      {
        inherit shell lupa dome-app;
        default = dome-app;
      })
    // {
      launcher = launcherPkg;
    };
in
packages
