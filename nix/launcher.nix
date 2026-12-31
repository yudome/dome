{ pkgs, lib, system, toolchains }:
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
    pkgs.jq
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
    pkgs.procps
  ]
  ++ lib.optional (!isLinux) pkgs.flock;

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

  buckconfig = lib.generators.toINI { } {
    dome = {
      nix = "1";
      rust = "${tc.rust}";
      zig = "${tc.zig}";
      cc = "${tools}/bin/cc";
      cxx = "${tools}/bin/c++";
      ar = "${tools}/bin/ar";
      as = "${tools}/bin/as";
      ld = "${tools}/bin/ld";
      nm = "${tools}/bin/nm";
      objcopy = "${tools}/bin/objcopy";
      objdump = "${tools}/bin/objdump";
      ranlib = "${tools}/bin/ranlib";
      readelf = "${tools}/bin/readelf";
      strip = "${tools}/bin/strip";
      env = "${pkgs.coreutils}/bin/env";
      wayland_scanner = lib.optionalString isLinux "${waylandScanner}/bin/wayland-scanner";
      wayland_protocols = lib.optionalString isLinux "${waylandProtocols}/share/wayland-protocols";
      include_paths = lib.concatStringsSep ":" includeDirs;
      lib_paths = lib.concatStringsSep ":" libDirs;
      sh = "${tools}/bin/sh";
      python = "${python}/bin/python3";
      tar = "${pkgs.gnutar}/bin/tar";
      zig_target = lib.optionalString isLinux "x86_64-linux-gnu.${lib.versions.majorMinor pkgs.glibc.version}";
      zig_build_target = lib.optionalString isLinux "${builtins.head (lib.splitString "-" system)}-linux-musl";
    };
  };

  certificates = "${cacert}/etc/ssl/certs/ca-bundle.crt";
  nativelink = import ./nativelink.nix { inherit lib actionPath certificates isLinux; };

  nativelinkService = {
    inherit (nativelink) slice;
    serviceConfig = nativelink.serviceConfig // {
      ExecStart = "${dome}/bin/dome daemon serve";
      Slice = nativelink.slice.name;
    };
  };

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

  caseLines = lib.concatStringsSep "\n" (
    lib.mapAttrsToList (name: args: "${name}) set -- ${toString args} \"$@\" ;;") commands
  );

  assignments = lib.mapAttrsToList (name: value: "[${name}]=${lib.escapeShellArg value}") nativelink.settings;

  header = ''
    shopt -s extglob inherit_errexit
    case ":$PATH:" in *":${tools}/bin:"*) ;; *) export PATH=${pathPrefix}:''${PATH:-/usr/bin:/bin} ;; esac
    ROOT=''${DOME_WORKSPACE:-''${BUILD_WORKSPACE_DIRECTORY:-}}
    place=$PWD
    while [ -z "$ROOT" ] && [ "$place" ]; do
      if [ -f "$place/BUCK" ] && [ -f "$place/.buckconfig" ]; then ROOT=$place; fi
      place=''${place%/*}
    done
    if [ -z "$ROOT" ] && [ "$*" != 'daemon serve' ]; then
      echo 'dome: not in a Dome checkout; set DOME_WORKSPACE' >&2
      exit 2
    fi
    if [ "$ROOT" ]; then
      ROOT=$(realpath "$ROOT")
      export DOME_WORKSPACE=$ROOT
    fi
    export DOME_LAUNCHER=${placeholder "out"}/bin/dome
    export DOME_NIX=1
    export SSL_CERT_FILE=${certificates} GIT_SSL_CAINFO=${certificates} NIX_SSL_CERT_FILE=${certificates}
    GC_ROOT=
    case $0 in /nix/store/*/*/*) GC_ROOT=''${0%/*/*} ;; esac
    MAC=${lib.optionalString (!isLinux) "1"}
    BUCK2=${tc.buck2}/bin/buck2
    NATIVELINK=${tc.nativelink}/bin/nativelink
    NATIVELINK_CONFIG=${pkgs.writeText "nativelink.json" (builtins.toJSON nativelink.config)}
    PRELUDE=${tc.prelude}
    SYSTEM=${systemId}
    GLIBC=${lib.optionalString isLinux pkgs.glibc.version}
    PATCHELF=${lib.optionalString isLinux "${pkgs.patchelf}/bin/patchelf"}
    BUCKCONFIG=${lib.escapeShellArg buckconfig}
    SLICE=${nativelink.slice.name}
    SLICE_TASKS=${nativelink.slice.sliceConfig.TasksMax}
    UNIT_PROPERTIES=(${toString (lib.mapAttrsToList (name: value: "--property=${name}=${value}") nativelink.serviceConfig)})
    declare -A SETTINGS=(${toString assignments})
    VK_DRIVERS=
    ${lib.optionalString isLinux ''
      if [ -e /etc/NIXOS ]; then
        export LD_LIBRARY_PATH=/run/opengl-driver/lib
      else
        export LD_LIBRARY_PATH=/usr/lib
      fi
      for place in /dev/dri/renderD*; do [ -e "$place" ] || VK_DRIVERS=${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json; done
    ''}
    case ''${0##*/} in
      ${caseLines}
    esac
  '';

  dome = pkgs.writeShellApplication {
    name = "dome";
    text = lib.concatStringsSep "\n" (
      [ header ]
      ++ map (name: builtins.readFile (../tools/launcher + "/${name}.sh")) [
        "common"
        "setup"
        "service"
        "report"
        "cache"
        "affected"
        "release"
        "host"
        "main"
      ]
      ++ [ "main \"$@\"" ]
    );
  };

  launcherPkg = pkgs.runCommand "dome-apps" { } ''
    ${pkgs.shellcheck-minimal}/bin/shellcheck -s bash -S warning -e SC1090,SC2034,SC2164 ${../tools}/*.sh ${../build/fetch.sh}
    mkdir -p $out/bin
    for name in dome ${toString (lib.attrNames commands)}; do
      ln -s ${dome}/bin/dome $out/bin/$name
    done
  '';
in
{
  inherit
    dome
    tools
    pathDirs
    pathPrefix
    actionPath
    launcherPkg
    commands
    nativeLibs
    extraDevs
    includeDirs
    libDirs
    pkgConfigDirs
    systemId
    nativelinkService
    ;
}
