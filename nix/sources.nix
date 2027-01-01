{ pkgs, lib }:
let
  files =
    let
      parse = path:
        let
          matches = builtins.filter builtins.isList (builtins.split "(dome_(archive|file)\\([^)]*\\))" (builtins.readFile path));
          one = match:
            let
              block = lib.replaceStrings [ "\n" ] [ " " ] (builtins.head match);
              sha = builtins.match ''.*sha256 = "([0-9a-f]{64})".*'' block;
              url = builtins.match ".*urls = .\"([^\"]+)\".*" block;
            in
            if sha != null && url != null then { sha256 = builtins.head sha; urls = [ (builtins.head url) ]; } else null;
        in
        builtins.filter (found: found != null) (map one matches);
      parsed = lib.concatMap parse [
        ../third-party/desktop/BUCK
        ../third-party/agent/BUCK
        ../assets/BUCK
        ../daemon/BUCK
      ];
      extra = [
        { sha256 = "0260cb3610c3c3a0aea24093f679f18e8e8f4bb42c8093aac7608ebbde70a6d5"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/fr.xml" ]; }
        { sha256 = "05aca0ed4d49fbdf231e658d9d3956a7896527cad6444fcd912f0dc2346d6f64"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/id.xml" ]; }
        { sha256 = "1247fc11f058a65a7c63c1766d611b58e5f22d3ec6e47d8656e195b1c1ac70cc"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/uk.xml" ]; }
        { sha256 = "14d0e9bb5003c085250df4ac7bd7ba1e26d92e74174d7a3a2f42dc16e07fb155"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/en.xml" ]; }
        { sha256 = "217490b4db8acdc0f27589874d6c3379d3c877c6dda00a25b782f6dd995f7015"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/th.xml" ]; }
        { sha256 = "3a5cb016c557a2175855c392d753eb7d28a2b11f817d6c0e151a0bba50cfa162"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/nl.xml" ]; }
        { sha256 = "3ff6d540be0bc5228195bf072bde42117ea17945a5c2061add5d3cf97d6bb524"; urls = [ "https://gitlab.freedesktop.org/wlroots/wlr-protocols/-/raw/a741f0ac5d655338a5100fc34bc8cec87d237346/unstable/wlr-virtual-pointer-unstable-v1.xml" ]; }
        { sha256 = "3fffc2f2e662330cb965e5be13b8224e417822ad0b20ae0b8f205f098a212cb0"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/vi.xml" ]; }
        { sha256 = "4567afe74b0b65a1f07ce259867cd9b4b30901d56b8464be5d748873f97e792c"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/ru.xml" ]; }
        { sha256 = "74b6889ca7ad882b547e388a1e36a576ab4bdf00d12f59381eea286be44b15d3"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/ja.xml" ]; }
        { sha256 = "7ad7870003ecd592cae47dc19d277a609b7f18fd7b7be012623cf3225a7294f5"; urls = [ "https://gitlab.freedesktop.org/wlroots/wlroots/-/raw/0.18.2/protocol/virtual-keyboard-unstable-v1.xml" ]; }
        { sha256 = "80488694c4a6428d725de005a875fb8dd199f1c5d290522648a988a724aaf1ff"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/it.xml" ]; }
        { sha256 = "818b10e50a5e81a05603f088aba6746584f88a03bb290b1fcf78b792b916de43"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/ar.xml" ]; }
        { sha256 = "820de5034133077d2baa31464de0c91e748ae3c659880c2918bf6a55e560a282"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/zh.xml" ]; }
        { sha256 = "87e0b9c837aecd6977f76f3c47d73088b7159871f5d979dc1840f6cadb5e2ed8"; urls = [ "https://gitlab.freedesktop.org/wlroots/wlr-protocols/-/raw/a741f0ac5d655338a5100fc34bc8cec87d237346/unstable/wlr-layer-shell-unstable-v1.xml" ]; }
        { sha256 = "903d227cefd905301157fe2f3fac20db905b173ce254586d727d5efee4570909"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/tr.xml" ]; }
        { sha256 = "a218aeb90eb919826ed8bddc174941ba45713e03be87ae11f8d0529363c3a2e6"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/ko.xml" ]; }
        { sha256 = "aa680b9ef75ac15843cb39cada6b7fd7f0bb1a8084bd237252bbc79fe1a8a336"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/pt.xml" ]; }
        { sha256 = "af090fb0b18517b5692a710e74ff52dcbffe1c18ff5de54e35d8e5f3ba97edd7"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/es.xml" ]; }
        { sha256 = "af724a245fc334274db3f6c0b15189d54d1fb339bc60599407baab6079925b88"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/de.xml" ]; }
        { sha256 = "c86d28c1ad8aadc2e087d230ac3dab36bd974798782d24d8583dfb6ad9ff99a0"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/hi.xml" ]; }
        { sha256 = "eeec2511a6552995f294ed113fe977f8fdc66df34410ed0463380d14ad0376a6"; urls = [ "https://raw.githubusercontent.com/unicode-org/cldr/release-49/common/annotations/pl.xml" ]; }
      ];
    in
    builtins.attrValues (builtins.listToAttrs (map (file: { name = file.sha256; value = file; }) (parsed ++ extra)));

  git = {
    name = "rune-7fa2d4ae877264c2.git";
    repo = "https://github.com/yudome/rune";
    rev = "d2539dd6f08b4a934e83493ae3f476f2b1373bf7";
    archive = "https://github.com/yudome/rune/archive/d2539dd6f08b4a934e83493ae3f476f2b1373bf7.tar.gz";
    hash = "sha256-4NHE3/5hslYZk6jHu1rZ4pRRSI2ES6U+jJPoLdyAOYo=";
  };
  manifest = { inherit files; git = [ git ]; };
  mapped = map (
    file:
    let
      drv = pkgs.fetchurl {
        urls = file.urls;
        hash = builtins.convertHash { hash = "sha256:${file.sha256}"; toHashFormat = "sri"; };
        name = file.sha256;
      };
    in
    {
      inherit (file) sha256;
      inherit drv;
    }
  ) files;
  runeArchive = pkgs.fetchurl {
    url = git.archive;
    hash = git.hash;
    name = "rune-${git.rev}.tar.gz";
  };
  vaxisArchive = pkgs.fetchurl {
    url = "https://github.com/rockorager/libvaxis/archive/25b4bd7371cc3c32049e103ab292a525a1ecb7a7.tar.gz";
    hash = "sha256-OeBasVPw3P8kNaAt6EWf5fFTzIVOdXoQoMoF1QkvJqg=";
  };
  uucodeArchive = pkgs.fetchurl {
    url = "https://github.com/jacobsandlund/uucode/archive/1fb73433bba5d93366c57f23ff2e9d7939746500.tar.gz";
    hash = "sha256-nldPW3LAf0Jusx4mBIYPIroPxfnMtE70TjISpekAGCg=";
  };
  zigPackages = pkgs.runCommand "dome-zig-packages" {
    nativeBuildInputs = [
      pkgs.gnutar
      pkgs.gzip
    ];
  } ''
    mkdir -p $out/zig-1193939898-451
    pack() {
      src="$1"
      hash="$2"
      shift 2
      mkdir -p "$NIX_BUILD_TOP/up" "$NIX_BUILD_TOP/pack/$hash"
      tar -xzf "$src" -C "$NIX_BUILD_TOP/up" --strip-components=1
      for path in "$@"; do
        cp -a "$NIX_BUILD_TOP/up/$path" "$NIX_BUILD_TOP/pack/$hash/"
      done
      (cd "$NIX_BUILD_TOP/pack" && tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -cf - "$hash" | gzip -n) > "$out/zig-1193939898-451/$hash.tar.gz"
      rm -rf "$NIX_BUILD_TOP/up" "$NIX_BUILD_TOP/pack/$hash"
    }
    pack ${vaxisArchive} vaxis-0.6.0-BWNV_G8gDgCNWI48cFKWal2NROjTRQXumw3ssMDeD6jt LICENSE build.zig build.zig.zon include src
    pack ${uucodeArchive} uucode-0.2.0-ZZjBPm6FVgBcY-79AHV8ckQj86z0JwOyVyj89VeZrEiv LICENSE.md README.md build.zig build.zig.zon src ucd
  '';
  downloads = pkgs.runCommand "dome-sources" {
    nativeBuildInputs = [
      pkgs.gnutar
      pkgs.gzip
      pkgs.xz
      pkgs.zstd
      pkgs.bzip2
    ];
  } ''
    mkdir -p $out
    ${lib.concatMapStringsSep "\n" (item: "ln -s ${item.drv} $out/${item.sha256}") mapped}
    rune="$NIX_BUILD_TOP/rune"
    mkdir -p "$rune"
    tar -xzf ${runeArchive} -C "$rune" --strip-components=1
    mv "$rune" "$out/${git.rev}.src"
    mkdir -p "$out/zig-1193939898-451"
    cp ${zigPackages}/zig-1193939898-451/*.tar.gz "$out/zig-1193939898-451/"
  '';
in
{
  inherit downloads runeArchive manifest;
}
