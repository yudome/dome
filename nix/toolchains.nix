{ pkgs, lib }:
let
  inherit (pkgs) stdenv;
  isLinux = stdenv.hostPlatform.isLinux;
  system = stdenv.hostPlatform.system;

  buck2Version = "2026-12-15";
  buck2Hashes = {
    x86_64-linux = "sha256-GzDvnJOpPI3z20PCT4Ck+S4fLKoru1p0dtlA5MlGU3A=";
    aarch64-darwin = "sha256-hDeGePB0XbeY52VlI5D+e2vPMoZ9A70Fyv21IMRIxWQ=";
    x86_64-darwin = "sha256-cIlBMZaqF0AiHxG67nyjYxrnzQCu80Drcv+U+wpsUYs=";
  };
  buck2Targets = {
    x86_64-linux = "x86_64-unknown-linux-gnu";
    aarch64-darwin = "aarch64-apple-darwin";
    x86_64-darwin = "x86_64-apple-darwin";
  };

  nativelinkVersion = "1.10.3";
  nativelinkHashes = {
    x86_64-linux = "sha256-M4Wwl5evdcTlPVphwkZi6Qn/qAluGULXgb0h5nCV7ac=";
    aarch64-linux = "sha256-2KU6Rh9Nc2UVxvHZkNs6b5Gk9ZIQF38xAJZwGECCIHQ=";
    aarch64-darwin = "sha256-s/rDl5EUSGGu7aNmQSNZcPrnhdbZHXPKcwIZk1/dzv4=";
  };
  nativelinkTargets = {
    x86_64-linux = "x86_64-unknown-linux-musl";
    aarch64-linux = "aarch64-unknown-linux-musl";
    aarch64-darwin = "aarch64-apple-darwin";
  };

  zigVersion = "0.17.1";
  zigHashes = {
    x86_64-linux = "sha256-NYGGPjy8/Q/ODvxoLOfp6T2pZmipd3kdNWom0qfpsXo=";
    aarch64-darwin = "sha256-dfG8eh6YUvF+yaDBiV92fE7FbUa8ioNJIO7OHQNZ3Y0=";
  };
  zigTargets = {
    x86_64-linux = "x86_64-linux";
    aarch64-darwin = "aarch64-macos";
  };

  rustVersion = "1.101.0";
  rustBase = "https://static.rust-lang.org/dist/2026-12-24";
  rustParts = {
    x86_64-linux = {
      triple = "x86_64-unknown-linux-gnu";
      rustc = "sha256-5LAVy9LMir1Eq3npf4E+n2BTBp7xyzCTgp0vJeGmuu0=";
      std = "sha256-YRTfkkWbASFEps3v13eVSTRKEVyxRdVVQaUcuncZs7Q=";
      clippy = "sha256-9cRRbC5p2VoQ7iED1yNHBlS5uKsXxJmCdzbfUimepA8=";
    };
    aarch64-darwin = {
      triple = "aarch64-apple-darwin";
      rustc = "sha256-NjJV/GOD52kU9ElJnTJi//p87b0fMUH0OgQmVjcu0fQ=";
      std = "sha256-cSJnhSlQfISIH+GR+ivm0oAUucv3NyOFPRYWgL/+Kw0=";
      clippy = "sha256-RwpKdgfliAp0Q33XjkRl8+VdWc2tdjOKvmg52+ll6B4=";
    };
  };
  rustSrc =
    { name, hash }:
    pkgs.fetchurl {
      url = "${rustBase}/${name}-${rustVersion}-${rustParts.${system}.triple}.tar.xz";
      hash = hash;
      name = "${name}-${rustVersion}-${rustParts.${system}.triple}.tar.xz";
    };
  rust = stdenv.mkDerivation {
    pname = "dome-rust";
    version = rustVersion;
    nativeBuildInputs = [
      pkgs.gnutar
      pkgs.xz
    ]
    ++ lib.optionals isLinux [
      pkgs.autoPatchelfHook
      pkgs.patchelf
    ];
    buildInputs = lib.optionals isLinux [ pkgs.stdenv.cc.cc.lib pkgs.zlib ];
    autoPatchelfIgnoreMissingDeps = true;
    dontStrip = true;
    unpackPhase = ''
      mkdir -p ready
      for archive in ${
        lib.concatStringsSep " " [
          "${rustSrc {
            name = "rustc";
            hash = rustParts.${system}.rustc;
          }}"
          "${rustSrc {
            name = "rust-std";
            hash = rustParts.${system}.std;
          }}"
          "${rustSrc {
            name = "clippy";
            hash = rustParts.${system}.clippy;
          }}"
        ]
      }; do
        rm -rf part
        mkdir part
        tar -xf "$archive" -C part --strip-components=1
        for piece in $(cat part/components); do
          if [ -d "part/$piece" ]; then
            cp -a "part/$piece/." ready/
          elif [ -e "part/$piece" ]; then
            cp -a "part/$piece" ready/
          fi
        done
      done
      find ready -name manifest.in -delete
      rm -rf ready/share
    '';
    installPhase = ''
      mkdir -p $out
      cp -a ready/. $out/
    '';
    passthru = { inherit rustVersion; };
  };

  buck2 = stdenv.mkDerivation {
    pname = "dome-buck2";
    version = buck2Version;
    src = pkgs.fetchurl {
      url = "https://github.com/meta/buck2/releases/download/${buck2Version}/buck2-${buck2Targets.${system}}.zst";
      hash = buck2Hashes.${system};
    };
    nativeBuildInputs = [ pkgs.zstd ] ++ lib.optionals isLinux [ pkgs.autoPatchelfHook ];
    buildInputs = lib.optionals isLinux [ pkgs.stdenv.cc.cc.lib ];
    autoPatchelfIgnoreMissingDeps = true;
    dontStrip = true;
    unpackPhase = ''
      zstd -d "$src" -o buck2
    '';
    installPhase = ''
      install -Dm755 buck2 $out/bin/buck2
    '';
  };

  nativelink = stdenv.mkDerivation {
    pname = "dome-nativelink";
    version = nativelinkVersion;
    src = pkgs.fetchurl {
      url = "https://github.com/TraceMachina/nativelink/releases/download/v${nativelinkVersion}/nativelink-${nativelinkVersion}-${nativelinkTargets.${system}}.tar.gz";
      hash = nativelinkHashes.${system};
    };
    dontStrip = true;
    sourceRoot = ".";
    unpackPhase = ''
      tar -xzf "$src"
    '';
    installPhase = ''
      install -Dm755 nativelink $out/bin/nativelink
    '';
  };

  zig = stdenv.mkDerivation {
    pname = "dome-zig";
    version = zigVersion;
    src = pkgs.fetchurl {
      url = "https://ziglang.org/download/${zigVersion}/zig-${zigTargets.${system}}-${zigVersion}.tar.xz";
      hash = zigHashes.${system};
    };
    nativeBuildInputs = [ pkgs.gnutar pkgs.xz ]
    ++ lib.optionals isLinux [
      pkgs.autoPatchelfHook
      pkgs.patchelf
    ];
    buildInputs = lib.optionals isLinux [ pkgs.stdenv.cc.cc.lib ];
    autoPatchelfIgnoreMissingDeps = true;
    dontStrip = true;
    unpackPhase = ''
      tar -xJf "$src" --strip-components=1
    '';
    installPhase = ''
      mkdir -p $out
      cp -a ./. $out/
    '';
  };
in
{
  inherit buck2 nativelink zig rust;
  prelude = import ./prelude.nix { inherit pkgs lib; };
}
