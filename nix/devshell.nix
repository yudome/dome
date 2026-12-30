{ pkgs, lib, launcher, ... }:
pkgs.mkShell (
  launcher.env
  // {
    name = "dome";
    packages = [ launcher.tools ] ++ launcher.nativeLibs ++ launcher.extraDevs ++ [
      pkgs.python3
      pkgs.gh
      pkgs.rsync
      pkgs.reindeer
      pkgs.git
      pkgs.curl
      pkgs.openssl
      pkgs.coreutils
      pkgs.gnutar
      pkgs.gzip
      pkgs.xz
      pkgs.zstd
      pkgs.which
    ]
    ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.util-linux ];
    shellHook = ''
      export PATH=${launcher.pathPrefix}:"$PATH"
      export SSL_CERT_FILE=${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt
      export GIT_SSL_CAINFO="$SSL_CERT_FILE"
      export NIX_SSL_CERT_FILE="$SSL_CERT_FILE"
    '';
  }
)
