{ pkgs, lib, self, system, toolchains }:
let
  inherit (pkgs) stdenv;
  isLinux = stdenv.hostPlatform.isLinux;
  tc = toolchains;

  python = pkgs.python3;
  bash = pkgs.bash;
  cacert = pkgs.cacert;
  bintools = pkgs.stdenv.cc.bintools;

  nativeLibs =
    if isLinux then [
      pkgs.ffmpeg
      pkgs.sdl3
      pkgs.mpv-unwrapped
      pkgs.systemdLibs
      pkgs.glib
      pkgs.polkit
      pkgs.pipewire
      pkgs.libjpeg_turbo
      pkgs.libwebp
      pkgs.libxkbcommon
      pkgs.libghostty-vt
      pkgs.wayland
      pkgs.freetype
      pkgs.fontconfig
      pkgs.libpng
      pkgs.libglvnd
      pkgs.vulkan-loader
      pkgs.pam
      pkgs.luajit
      pkgs.gst_all_1.gstreamer
      pkgs.gst_all_1.gst-plugins-base
    ]
    else [ ];

  extraDevs =
    if isLinux then [
      pkgs.vulkan-headers
      pkgs.wayland-protocols
    ]
    else [ ];

  devOf = p: lib.getDev p;
  libOf = p: lib.getLib p;

  specialIncludes =
    if isLinux then [
      "${devOf pkgs.freetype}/include/freetype2"
      "${devOf pkgs.libpng}/include"
      "${devOf pkgs.libpng}/include/libpng16"
      "${devOf pkgs.glib}/include"
      "${devOf pkgs.glib}/include/glib-2.0"
      "${devOf pkgs.glib}/include/gio-unix-2.0"
      "${devOf pkgs.glib}/lib/glib-2.0/include"
      "${libOf pkgs.glib}/lib/glib-2.0/include"
      "${devOf pkgs.polkit}/include"
      "${devOf pkgs.polkit}/include/polkit-1"
      "${devOf pkgs.pipewire}/include"
      "${devOf pkgs.pipewire}/include/pipewire-0.3"
      "${devOf pkgs.pipewire}/include/spa-0.2"
      "${devOf pkgs.sdl3}/include"
      "${devOf pkgs.sdl3}/include/SDL3"
      "${devOf pkgs.mpv-unwrapped}/include"
      "${devOf pkgs.mpv-unwrapped}/include/mpv"
      "${devOf pkgs.wayland}/include"
      "${devOf pkgs.libghostty-vt}/include"
      "${devOf pkgs.libglvnd}/include"
      "${pkgs.vulkan-headers}/include"
      "${devOf pkgs.systemdLibs}/include"
      "${devOf pkgs.ffmpeg}/include"
      "${devOf pkgs.luajit}/include"
      "${devOf pkgs.gst_all_1.gstreamer}/include/gstreamer-1.0"
      "${devOf pkgs.gst_all_1.gst-plugins-base}/include/gstreamer-1.0"
      "${devOf pkgs.pam}/include"
    ]
    else [ ];

  includeDirs =
    if isLinux then
      lib.unique ((map (p: "${devOf p}/include") nativeLibs) ++ specialIncludes)
    else [ ];

  libDirs = if isLinux then lib.unique (map (p: "${libOf p}/lib") nativeLibs) else [ ];

  pkgConfigDirs =
    if isLinux then
      lib.unique (
        lib.concatMap (p: [
          "${devOf p}/lib/pkgconfig"
          "${devOf p}/share/pkgconfig"
          "${libOf p}/lib/pkgconfig"
          "${libOf p}/share/pkgconfig"
        ]) nativeLibs
        ++ [
          "${devOf pkgs.wayland}/lib/pkgconfig"
          "${devOf pkgs.wayland-protocols}/lib/pkgconfig"
          "${devOf pkgs.wayland-protocols}/share/pkgconfig"
        ]
      )
    else [ ];

  waylandScanner = lib.getBin pkgs.wayland-scanner;
  waylandProtocols = pkgs.wayland-protocols;
  ccSuffix = lib.replaceStrings [ "-" ] [ "_" ] pkgs.stdenv.hostPlatform.config;

  cflags =
    if isLinux then lib.concatMapStringsSep " " (d: "-isystem ${d}") includeDirs else "";
  ldflags =
    if isLinux then
      lib.concatMapStringsSep " " (
        d: "-L${d} -rpath ${d} -rpath-link ${d}"
      ) libDirs
    else "";

  ccScript =
    if isLinux then
      ''
        #!${bash}/bin/bash
        set -eu
        name="''${0##*/}"
        unset NIX_CFLAGS_COMPILE NIX_LDFLAGS
        export NIX_CFLAGS_COMPILE_${ccSuffix}=${lib.escapeShellArg cflags}
        export NIX_LDFLAGS_${ccSuffix}=${lib.escapeShellArg ldflags}
        exec ${pkgs.stdenv.cc}/bin/"$name" "$@"
      ''
    else
      ''
        #!${bash}/bin/bash
        set -eu
        name="''${0##*/}"
        case "$name" in
          c++|g++) exec /usr/bin/clang++ "$@" ;;
          *) exec /usr/bin/clang "$@" ;;
        esac
      '';

  tools = pkgs.runCommand "dome-tools" {
    nativeBuildInputs = [ pkgs.coreutils pkgs.bash ];
  } ''
    mkdir -p $out/bin
    cat > $out/bin/dome-cc <<'EOF'
    ${ccScript}
    EOF
    chmod +x $out/bin/dome-cc
    for name in cc gcc c++ g++; do
      ln -s dome-cc $out/bin/$name
    done
    ln -s ${bash}/bin/bash $out/bin/sh
    cat > $out/bin/pkg-config <<'EOF'
    #!${bash}/bin/bash
    export PKG_CONFIG_PATH=${lib.escapeShellArg (lib.concatStringsSep ":" pkgConfigDirs)}
    export PKG_CONFIG_LIBDIR=${lib.escapeShellArg (lib.concatStringsSep ":" pkgConfigDirs)}
    exec ${pkgs.pkg-config}/bin/pkg-config "$@"
    EOF
    chmod +x $out/bin/pkg-config
    ${
      if isLinux then
        lib.concatMapStringsSep "\n" (
          tool: "ln -s ${bintools}/bin/${tool} $out/bin/${tool}"
        ) [ "ar" "as" "ld" "nm" "objcopy" "objdump" "ranlib" "readelf" "strip" ]
      else
        lib.concatMapStringsSep "\n" (
          tool:
          "printf '#!${bash}/bin/bash\\nexec /usr/bin/${tool} \"$@\"\\n' > $out/bin/${tool}; chmod +x $out/bin/${tool}"
        ) [ "ar" "as" "ld" "nm" "objcopy" "objdump" "ranlib" "readelf" "strip" ]
    }
  '';

  pathPkgs = [
    tc.buck2
    tc.nativelink
    python
    bash
    pkgs.coreutils
    pkgs.findutils
    pkgs.gnugrep
    pkgs.gnused
    pkgs.gawk
    pkgs.patch
    pkgs.git
    pkgs.ncurses
    pkgs.gnutar
    pkgs.gzip
    pkgs.xz
    pkgs.zstd
    pkgs.curl
    pkgs.openssl
    pkgs.rsync
    pkgs.which
    pkgs.pkg-config
    pkgs.gh
    pkgs.librsvg
  ]
  ++ lib.optionals isLinux [
    pkgs.util-linux
    waylandScanner
    pkgs.ffmpeg
    pkgs.zsh
  ];

  pathDirs =
    [ "${tools}/bin" "${tc.rust}/bin" "${tc.zig}" ]
    ++ lib.optionals isLinux [ "${lib.getBin pkgs.luajit}/bin" ]
    ++ map (p: "${lib.getBin p}/bin") pathPkgs;

  pathPrefix = lib.concatStringsSep ":" pathDirs;
  actionPath = pathPrefix;

  systemId =
    if isLinux then
      builtins.substring 0 16 (
        builtins.hashString "sha256" (
          lib.concatStringsSep " " (
            [
              "${tc.buck2}"
              "${tc.nativelink}"
              "${tc.rust}"
              "${tc.zig}"
              "${pkgs.stdenv.cc}"
              "${bintools}"
            ]
            ++ map toString nativeLibs
            ++ map toString extraDevs
          )
        )
      )
    else "";

  env = {
    DOME_NIX = "1";
    DOME_BUCK2 = "${tc.buck2}/bin/buck2";
    DOME_NATIVELINK = "${tc.nativelink}/bin/nativelink";
    DOME_NIX_RUST = "${tc.rust}";
    DOME_NIX_ZIG = "${tc.zig}";
    DOME_NIX_CC = "${tools}/bin/cc";
    DOME_NIX_CXX = "${tools}/bin/c++";
    DOME_NIX_AR = "${tools}/bin/ar";
    DOME_NIX_AS = "${tools}/bin/as";
    DOME_NIX_LD = "${tools}/bin/ld";
    DOME_NIX_NM = "${tools}/bin/nm";
    DOME_NIX_OBJCOPY = "${tools}/bin/objcopy";
    DOME_NIX_OBJDUMP = "${tools}/bin/objdump";
    DOME_NIX_RANLIB = "${tools}/bin/ranlib";
    DOME_NIX_READELF = "${tools}/bin/readelf";
    DOME_NIX_STRIP = "${tools}/bin/strip";
    DOME_NIX_ENV = "${pkgs.coreutils}/bin/env";
    DOME_NIX_WAYLAND_SCANNER =
      if isLinux then "${waylandScanner}/bin/wayland-scanner" else "";
    DOME_NIX_WAYLAND_PROTOCOLS =
      if isLinux then "${waylandProtocols}/share/wayland-protocols" else "";
    DOME_NIX_INCLUDES = lib.concatStringsSep ":" includeDirs;
    DOME_NIX_LIBDIRS = lib.concatStringsSep ":" libDirs;
    DOME_NIX_SH = "${tools}/bin/sh";
    DOME_NIX_PYTHON = "${python}/bin/python3";
    DOME_NIX_TAR = "${pkgs.gnutar}/bin/tar";
    DOME_NIX_ZIG_TARGET =
      if isLinux then "x86_64-linux-gnu.${lib.versions.majorMinor pkgs.glibc.version}" else "";
    DOME_NIX_GLIBC = if isLinux then pkgs.glibc.version else "";
    DOME_NIX_PATCHELF = if isLinux then "${pkgs.patchelf}/bin/patchelf" else "";
    DOME_NIX_ZIG_BUILD_TARGET =
      if isLinux then "${builtins.head (lib.splitString "-" system)}-linux-musl" else "";
    DOME_NIX_SYSTEM = systemId;
    DOME_NIX_PRELUDE = "${tc.prelude}";
    DOME_NIX_VK_DRIVER_FILES =
      if isLinux then "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json" else "";
    DOME_ACTION_PATH = actionPath;
  };

  launcherCode = pkgs.runCommand "dome-launcher-code" {
    nativeBuildInputs = [ pkgs.coreutils ];
  } ''
    mkdir -p $out/launcher
    cp -a ${self}/tools/launcher/. $out/launcher/
  '';
  launcherMain = "${launcherCode}/launcher/main.py";

  commands = {
    build = [ "build" ];
    test = [ "test" ];
    install = [ "install" ];
    run = [ "run" ];
    sim = [ "sim" ];
    lint = [ "lint" ];
    bench = [ "bench" ];
    doctor = [ "doctor" ];
    watch = [ "watch" ];
    profile = [ "profile" ];
    status = [ "status" ];
    workers = [ "workers" ];
    resources = [ "resources" ];
    cache = [ "cache" ];
    clean = [ "clean" ];
    daemon = [ "daemon" ];
    release = [ "release" ];
    notes = [ "notes" ];
    buck2 = [ "buck2" ];
    help = [ "help" ];
    vm = [ "run" "vm" ];
    link = [ "run" "link" ];
    plugin = [ "run" "plugin" ];
    icons = [ "run" "icons" ];
    blame = [ "run" "blame" ];
    dead-code = [ "run" "dead-code" ];
    desktop-gate = [ "run" "desktop-gate" ];
  };

  envLines = lib.concatStringsSep "\n" (
    lib.mapAttrsToList (k: v: "export ${k}=${lib.escapeShellArg v}") env
  );

  caseLines = lib.concatStringsSep "\n" (
    lib.mapAttrsToList (
      name: args: "${name}) set -- ${lib.concatStringsSep " " (args ++ [ "\"$@\"" ])} ;;"
    ) commands
  );

  wrapperText = ''
    #!${bash}/bin/bash
    set -eu
    name="''${0##*/}"
    root="''${DOME_WORKSPACE:-''${BUILD_WORKSPACE_DIRECTORY:-}}"
    if [ -z "$root" ]; then
      dir="$PWD"
      while [ "$dir" != "/" ]; do
        if [ -f "$dir/BUCK" ] && [ -f "$dir/.buckconfig" ]; then
          root="$dir"
          break
        fi
        parent="''${dir%/*}"
        [ "$parent" = "$dir" ] && break
        [ -z "$parent" ] && dir="/" || dir="$parent"
      done
    fi
    if [ -z "$root" ]; then
      echo "dome: not in a Dome checkout; set DOME_WORKSPACE" >&2
      exit 2
    fi
    export DOME_WORKSPACE="$root"
    export BUILD_WORKSPACE_DIRECTORY="$root"
    export DOME_LAUNCHER=${launcherMain}
    case "$0" in
      /nix/store/*/*/*) export DOME_NIX_GC_ROOT="''${0%/*/*}" ;;
    esac
    ${envLines}
    ${
      lib.optionalString isLinux ''
        export LD_LIBRARY_PATH="/usr/lib''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
        if ls /dev/dri/renderD* >/dev/null 2>&1; then unset DOME_NIX_VK_DRIVER_FILES; fi
      ''
    }
    export PATH=${pathPrefix}:"''${PATH:-/usr/bin:/bin}"
    export SSL_CERT_FILE=${cacert}/etc/ssl/certs/ca-bundle.crt
    export GIT_SSL_CAINFO="$SSL_CERT_FILE"
    export NIX_SSL_CERT_FILE="$SSL_CERT_FILE"
    case "$name" in
      dome) ;;
      ${caseLines}
    esac
    exec ${python}/bin/python3 ${launcherMain} "$@"
  '';

  wrapper = pkgs.writeText "dome-run" wrapperText;

  launcherPkg = pkgs.runCommand "dome-apps" {
    nativeBuildInputs = [ pkgs.coreutils ];
  } ''
    mkdir -p $out/bin
    install -m 755 ${wrapper} $out/bin/dome
    ${lib.concatStringsSep "\n" (
      lib.mapAttrsToList (name: _: "ln -s dome $out/bin/${name}") commands
    )}
  '';
in
{
  inherit
    env
    tools
    pathDirs
    pathPrefix
    actionPath
    launcherCode
    launcherMain
    launcherPkg
    commands
    nativeLibs
    extraDevs
    includeDirs
    libDirs
    pkgConfigDirs
    systemId
    ;
}
