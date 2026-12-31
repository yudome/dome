{ pkgs, lib, self, system, launcher, sources, toolchains, ... }:
let
  isLinux = pkgs.stdenv.hostPlatform.isLinux;
  inherit (launcher) launcherPkg;

  mkPackage =
    {
      name,
      targets,
      install,
    }:
    pkgs.stdenv.mkDerivation {
      pname = "dome-${name}";
      version = "0.1.0";
      src = self;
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
        mkdir -p "$HOME" "$XDG_CACHE_HOME" "$XDG_CONFIG_HOME" "$XDG_RUNTIME_DIR" "$TMPDIR" "$NIX_BUILD_TOP/src"
        cp -a $src/. $NIX_BUILD_TOP/src/
        chmod -R u+w $NIX_BUILD_TOP/src
        cd $NIX_BUILD_TOP/src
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
          ${launcherPkg}/bin/dome build --standalone --jobs "$jobs" ${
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
        cd $NIX_BUILD_TOP/src
        ${install}
      '';
    };

  daemon = mkPackage {
    name = "daemon";
    targets = [ "//daemon:yudaemond" ];
    install = ''
      mkdir -p $out/bin
      install -m 755 target/bin/daemon/yudaemond $out/bin/yudaemond
    '';
  };

  shell = mkPackage {
    name = "shell";
    targets = [ "//desktop/shell:shell" ];
    install = ''
      mkdir -p $out/bin
      install -m 755 target/bin/desktop/shell/dome-shell $out/bin/dome-shell
    '';
  };

  lupa = mkPackage {
    name = "lupa";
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
    targets = [ "//apps/oculus:oculus" ];
    install = ''
      mkdir -p $out/bin
      install -m 755 target/bin/apps/oculus/oculus $out/bin/oculus
    '';
  };

  malta = mkPackage {
    name = "malta";
    targets = [ "//apps/malta:mt" ];
    install = ''
      mkdir -p $out/bin
      install -m 755 target/bin/apps/malta/mt $out/bin/mt
      ln -s mt $out/bin/malta
    '';
  };

  dome = mkPackage {
    name = "dome";
    targets = [
      "//daemon:yudaemond"
      "//desktop/shell:shell"
      "//daemon/agent/crates/agentd:agentd"
      "//daemon/agent/crates/lupa:lupa-bin"
      "//daemon/agent/crates/voice:dome-speech"
      "//daemon/agent/crates/remote:dome-remote"
      "//tools:yudae-clock.so"
      "//assets:launcher-index"
    ];
    install = ''
      mkdir -p $out/bin $out/lib/yudae $out/share/yudae
      install -m 644 target/bin/assets/launcher-index.bin.gz $out/share/yudae/launcher-index.bin.gz
      ln -s yudaemond $out/bin/yudae
      install -m 755 target/bin/daemon/yudaemond $out/bin/yudaemond
      install -m 755 target/bin/desktop/shell/dome-shell $out/bin/dome-shell
      install -m 755 target/bin/daemon/agent/crates/agentd/agentd $out/bin/agentd
      install -m 755 target/bin/daemon/agent/crates/lupa/lupa $out/bin/lupa
      install -m 755 target/bin/daemon/agent/crates/voice/dome-speech $out/bin/dome-speech
      install -m 755 target/bin/daemon/agent/crates/remote/dome-remote $out/bin/dome-remote
      install -m 755 target/bin/tools/yudae-clock.so $out/lib/yudae/yudae-clock.so
    '';
  };

  dome-app = mkPackage {
    name = "dome-app";
    targets = [ "//:dome-app" ];
    install =
      if isLinux then
        ''
          mkdir -p $out/bin
          install -m 755 target/bin/apps/dome/dome-app $out/bin/dome-app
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
    link() {
      mkdir -p "$(dirname "$out/share/dome/target/bin/$2")"
      ln -s "${dome}/$1" "$out/share/dome/target/bin/$2"
    }
    link bin/yudaemond daemon/yudaemond
    link bin/dome-shell desktop/shell/dome-shell
    link lib/yudae/yudae-clock.so tools/yudae-clock.so
    link share/yudae/launcher-index.bin.gz assets/launcher-index.bin.gz
    patchShebangs $out/share/dome/vm $out/share/dome/system
  '';

  packages =
    (if isLinux then
      {
        inherit daemon shell lupa oculus malta dome dome-app source;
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
