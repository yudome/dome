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
    dome.agent = {
      accounts = [ "helper" ];
      memory = "512M";
      disk = "256M";
    };
    environment.etc."test/flake.nix".text = "{ outputs = _: { }; }";
    virtualisation.memorySize = 2048;
  };
  testScript = ''
    machine.wait_for_unit("multi-user.target")
    machine.succeed("su - user -c 'mt --version'")
    machine.fail("systemctl cat greetd.service")
    machine.fail("test -e /run/current-system/sw/bin/dome-shell")
    machine.fail("test -e /etc/systemd/user/yudaemond.service")
    machine.succeed("systemctl is-active home-helper.mount && findmnt -M /home/helper -t ext4 -O nodev,nosuid")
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

    with subtest("an agent account cannot use up the machine or reach the local network"):
        uid = machine.succeed("id -u helper").strip()
        machine.fail("su - helper -c 'head -c 300M /dev/zero > ~/big'")
        machine.succeed("rm /home/helper/big && test $(stat -c %a:%U /home/helper) = 700:helper")
        assert machine.succeed(f"cat /sys/fs/cgroup/user.slice/user-{uid}.slice/memory.max").strip() == str(512 * 1024 * 1024)
        address = machine.succeed("ip -4 -j addr show eth1 | jq -r '.[0].addr_info[0].local'").strip()
        machine.succeed(f"su - user -c 'echo > /dev/tcp/{address}/22' && su - helper -c 'echo > /dev/tcp/127.0.0.1/22'")
        machine.fail(f"su - helper -c 'echo > /dev/tcp/{address}/22'")

    with subtest("the main account enters it without a password, not the other way round"):
        machine.succeed("systemd-run --wait --uid=user -p PAMName=login as-agent helper touch /home/helper/entered")
        machine.wait_until_succeeds("test $(stat -c %U /home/helper/entered) = helper")
        machine.execute("systemd-run --wait --uid=helper -p PAMName=login machinectl --no-ask-password -q shell user@ /run/current-system/sw/bin/touch /home/user/entered")
        machine.fail("test -e /home/user/entered")
  '';
}
