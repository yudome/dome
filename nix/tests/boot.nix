{
  pkgs,
  platform,
  edition,
}:
pkgs.testers.runNixOSTest {
  name = "dome-agent-boot";
  node.pkgsReadOnly = false;
  nodes.machine = {
    imports = [
      platform
      edition
    ];
    dome.performance.kernel = "stock";
    dome.virtualization.enable = true;
    dome.agent.accounts = [ "helper" ];
    environment.etc."test/flake.nix".text = "{ outputs = _: { }; }";
    virtualisation.memorySize = 2048;
  };
  testScript = ''
    machine.wait_for_unit("multi-user.target")
    machine.succeed("su - user -c 'mt --version'")
    machine.fail("systemctl cat greetd.service")
    machine.succeed("test -e /etc/dome/source/config/hypr/hyprland.lua")
    machine.wait_for_unit("sshd.service")
    machine.fail("su - user -c 'cat /etc/shadow'")
    machine.wait_until_succeeds("test -S /run/user/$(id -u user)/dome/agent.sock")
    machine.succeed("test $(stat -c %a:%U /run/user/$(id -u user)/dome/agent.sock) = 600:user")

    with subtest("an agent account has its own space and nothing else"):
        machine.succeed("mkdir -p /etc/nixos && cp -L /etc/test/flake.nix /etc/nixos/ && echo mine > /home/user/secret")
        machine.wait_until_succeeds("test -S /run/user/$(id -u helper)/systemd/private")
        machine.succeed("test $(id -u user) = 1000")
        machine.succeed("su - helper -c 'echo own > ~/own && test -w /dev/kvm && nix-store --version'")
        before = machine.succeed("readlink -f /run/current-system /nix/var/nix/profiles/system; cat /etc/nixos/flake.nix")
        for refused in [
            "cat /home/user/secret",
            "ls /run/user/$(id -u user)/dome",
            "sudo -n true",
            "touch /etc/nixos/flake.nix",
            "ln -sfn /tmp /nix/var/nix/profiles/system",
            "nix-env -p /nix/var/nix/profiles/system --set $(readlink -f /run/current-system)",
            "/run/current-system/bin/switch-to-configuration test",
            "mt -y --system install hello",
            "systemctl --no-ask-password stop sshd.service",
            "systemctl --no-ask-password reboot",
        ]:
            print(machine.fail(f"su - helper -c '{refused}' 2>&1 < /dev/null"))
        assert before == machine.succeed("readlink -f /run/current-system /nix/var/nix/profiles/system; cat /etc/nixos/flake.nix")
        machine.succeed("systemctl is-active sshd.service")
  '';
}
