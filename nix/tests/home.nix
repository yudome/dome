{
  pkgs,
  lib,
  platform,
  edition,
}:
let
  stub = pkgs.writeShellScriptBin "yudaemond" "exec sleep infinity";
in
pkgs.testers.runNixOSTest {
  name = "dome-home";
  node.pkgsReadOnly = false;
  nodes.machine = {
    imports = [
      platform
      edition
    ];
    dome = {
      packages = lib.genAttrs [ "dome" "oculus" "nativelink" ] (_: stub) // {
        source = pkgs.runCommand "dome-source" { passthru.runtime = [ ]; } ''
          mkdir -p $out/share/dome
          cp -r ${../../config} $out/share/dome/config
          cp -r ${../../settings} $out/share/dome/settings
        '';
      };
      malta.enable = false;
      maintenance.enable = false;
      features.flatpak.enable = false;
      performance.kernel = "stock";
    };
    systemd.services.greetd.enable = false;
    boot.loader.grub.enable = false;
    virtualisation.memorySize = 3072;
    specialisation.trimmed.configuration.hjem.users.user.xdg.config.files = {
      foot.enable = false;
      lazygit.enable = false;
    };
  };
  testScript = ''
    base = machine.succeed("readlink -f /run/current-system").strip()
    config = "/home/user/.config"

    def switch(system):
        machine.succeed(f"{system}/bin/switch-to-configuration test")

    machine.wait_for_unit("multi-user.target")
    machine.wait_for_unit("hjem.target")
    machine.succeed(f"test -L {config}/hypr -a -e {config}/hypr/hyprland.lua")

    with subtest("dropped links go, own files stay"):
        machine.succeed(f"echo mine > {config}/own && chown user: {config}/own")
        switch(f"{base}/specialisation/trimmed")
        machine.fail(f"test -L {config}/foot")
        machine.fail(f"test -L {config}/lazygit")
        machine.succeed(f"grep mine {config}/own")

    with subtest("files in the way are kept"):
        machine.succeed(f"su user -c 'mkdir {config}/foot && echo mine > {config}/foot/foot.ini'")
        machine.succeed(f"su user -c 'mkdir /home/user/dots && echo mine > /home/user/dots/a && ln -s /home/user/dots {config}/lazygit'")
        switch(base)
        machine.succeed(f"test -L {config}/foot && grep mine {config}/foot.before-dome/foot.ini")
        machine.succeed("grep mine /home/user/dots/a")
        machine.succeed(f"readlink {config}/lazygit | grep dome")

    with subtest("edited settings stay"):
        machine.succeed(f"echo mine > {config}/kdeglobals")
        switch(f"{base}/specialisation/trimmed")
        switch(base)
        machine.succeed(f"grep mine {config}/kdeglobals")
        machine.succeed(f"readlink {config}/foot | grep dome")
  '';
}
