{ pkgs, lib, launcher, ... }:
pkgs.mkShell {
  name = "dome";
  packages = [
    launcher.dome
    launcher.tools
    pkgs.reindeer
  ]
  ++ launcher.nativeLibs
  ++ launcher.extraDevs;
  shellHook = ''
    export PATH=${launcher.pathPrefix}:"$PATH"
    export SSL_CERT_FILE=${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt
    export GIT_SSL_CAINFO="$SSL_CERT_FILE"
    export NIX_SSL_CERT_FILE="$SSL_CERT_FILE"
  '';
}
