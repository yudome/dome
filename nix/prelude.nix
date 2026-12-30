{ pkgs, lib }:
pkgs.runCommand "buck2-prelude-patched" {
  nativeBuildInputs = [
    pkgs.gnutar
    pkgs.gzip
    pkgs.gnused
    pkgs.gnugrep
  ];
} ''
  mkdir -p $out
  tar -xzf ${pkgs.fetchurl {
    url = "https://github.com/facebook/buck2/archive/5dfdf1e344924cf034eeb3ef0352ad3ae6659022.tar.gz";
    hash = "sha256-khMg6Kz0Wl+/CxlG5GizQmYezB+9EP6Xnr2fOZXFuCw=";
  }} -C $out --strip-components=2 buck2-5dfdf1e344924cf034eeb3ef0352ad3ae6659022/prelude
  grep -rlI '/usr/bin/env' $out | while IFS= read -r file; do
    sed -i "s|/usr/bin/env|${pkgs.coreutils}/bin/env|g" "$file"
  done
''
