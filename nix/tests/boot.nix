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
  '';
}
