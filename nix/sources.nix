{ pkgs, lib }:
let
  manifest = builtins.fromJSON (builtins.readFile ./sources.json);
  mapped = map (
    file:
    let
      drv = pkgs.fetchurl {
        urls = file.urls;
        hash = file.hash;
        name = file.sha256;
      };
    in
    {
      inherit (file) sha256;
      inherit drv;
    }
  ) manifest.files;
  git = builtins.head manifest.git;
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
