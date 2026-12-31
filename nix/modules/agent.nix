{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.dome;
  agents = cfg.agent.accounts;
  uidOf = name: 2000 + lib.mod (lib.fromHexString (lib.substring 0 6 (builtins.hashString "sha256" name))) 2000;
  each = f: lib.listToAttrs (map f agents);
  enter = pkgs.writeShellApplication {
    name = "as-agent";
    text = ''
      if [ $# -eq 0 ]; then
        echo "use: as-agent ACCOUNT [COMMAND...]; accounts: ${toString agents}" >&2
        exit 2
      fi
      account=$1
      shift
      if [ $# -eq 0 ]; then exec machinectl -q shell "$account@"; fi
      exec machinectl -q shell "$account@" ${pkgs.runtimeShell} -lc 'exec "$@"' as-agent "$@"
    '';
  };
  admins = lib.concatMap (group: config.users.groups.${group}.members or [ ]) [
    "wheel"
    "docker"
    "libvirtd"
    "disk"
    "podman"
    "incus-admin"
  ];
  trusted = config.nix.settings.trusted-users or [ ];
  risky = lib.filter (
    name:
    name == "root"
    || name == cfg.user
    || lib.elem name admins
    || lib.any (entry: lib.elem entry trusted) [
      name
      "*"
      "@users"
    ]
  ) agents;
in
{
  options.dome.agent = {
    accounts = lib.mkOption {
      type = lib.types.listOf (lib.types.strMatching "[a-z_][a-z0-9_-]*");
      default = [ ];
      example = [ "helper" ];
      description = "Accounts for agents. They have their own home, sandboxes and VMs, and can plan a system change with Malta but not activate one.";
    };
    memory = lib.mkOption {
      type = lib.types.str;
      default = "50%";
      description = "The most memory each agent account can use, its VMs included.";
    };
    disk = lib.mkOption {
      type = lib.types.strMatching "[1-9][0-9]*[MG]";
      default = "40G";
      description = "The disk space reserved for each agent account's home, its VMs included. Raising it grows the home at the next boot; lowering it does nothing.";
    };
    enable = lib.mkEnableOption "the headless agent profile";
    workspace = lib.mkOption {
      type = lib.types.str;
      default = "/var/lib/dome/workspace";
      description = "Where agent checkouts persist.";
    };
    authorizedKeys = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
    };
  };

  config = lib.mkMerge [
    (lib.mkIf (agents != [ ]) {
      users.users = lib.genAttrs agents (name: {
        isNormalUser = true;
        uid = uidOf name;
        linger = true;
        extraGroups = lib.optional cfg.virtualization.enable "kvm";
      });
      environment.systemPackages = [ enter ];
      security.polkit = {
        enable = true;
        extraConfig = ''
          polkit.addRule(function (action, subject) {
            if (action.id == "org.freedesktop.machine1.host-shell" &&
              subject.user == "${cfg.user}" &&
              ${builtins.toJSON agents}.indexOf(action.lookup("user")) >= 0) {
              return polkit.Result.YES;
            }
          });
        '';
      };
      networking.nftables.tables.dome-agents = {
        family = "inet";
        content = ''
          chain output {
            type filter hook output priority filter;
            meta skuid { ${lib.concatMapStringsSep ", " (name: toString (uidOf name)) agents} } goto agent
          }
          chain agent {
            meta l4proto { tcp, udp } th dport 53 accept
            ip daddr { 10.0.0.0/8, 100.64.0.0/10, 169.254.0.0/16, 172.16.0.0/12, 192.168.0.0/16 } goto refuse
            ip6 daddr { fc00::/7, fe80::/10 } goto refuse
          }
          chain refuse {
            meta l4proto tcp reject with tcp reset
            reject
          }
        '';
      };
      systemd.slices = each (name: {
        name = "user-${toString (uidOf name)}";
        value = {
          overrideStrategy = "asDropin";
          sliceConfig = {
            MemoryMax = cfg.agent.memory;
            MemorySwapMax = "2G";
            CPUWeight = 50;
            TasksMax = 8192;
          };
        };
      });
      systemd.mounts = map (name: {
        what = "/var/lib/dome/agents/${name}.img";
        where = "/home/${name}";
        type = "ext4";
        options = "loop,nosuid,nodev";
        requires = [ "dome-agent-disk-${name}.service" ];
        after = [ "dome-agent-disk-${name}.service" ];
        unitConfig.DefaultDependencies = false;
        conflicts = [ "umount.target" ];
        before = [ "umount.target" ];
      }) agents;
      systemd.services =
        each (name: {
          name = "dome-agent-disk-${name}";
          value = {
            description = "Prepare disk for agent ${name}";
            unitConfig.RequiresMountsFor = [
              "/home"
              "/var/lib/dome/agents"
            ];
            restartIfChanged = false;
            path = [
              pkgs.e2fsprogs
              pkgs.util-linux
            ];
            serviceConfig = {
              Type = "oneshot";
              RemainAfterExit = true;
            };
            script = ''
              home=/home/${name} disk=/var/lib/dome/agents/${name}.img
              if mountpoint -q "$home"; then exit 0; fi
              if [ ! -e "$disk" ]; then
                if [ -n "$(ls -A "$home" 2>/dev/null)" ]; then
                  echo "$home has files already; move them away first" >&2
                  exit 1
                fi
                install -d -m 0700 /var/lib/dome/agents
                rm -f "$disk.new"
                touch "$disk.new"
                chattr +C "$disk.new" 2>/dev/null || true
                fallocate -l ${cfg.agent.disk} "$disk.new"
                mkfs.ext4 -q -m 0 -E nodiscard "$disk.new"
                mv "$disk.new" "$disk"
              fi
              fallocate -l ${cfg.agent.disk} "$disk"
            '';
          };
        })
        // each (name: {
          name = "dome-agent-home-${name}";
          value = {
            description = "Home of the agent account ${name}";
            wantedBy = [ "multi-user.target" ];
            unitConfig.RequiresMountsFor = [ "/home/${name}" ];
            restartIfChanged = false;
            path = [ pkgs.e2fsprogs pkgs.util-linux ];
            serviceConfig = {
              Type = "oneshot";
              RemainAfterExit = true;
            };
            script = ''
              home=/home/${name}
              mountpoint -q "$home"
              resize2fs "$(findmnt -no SOURCE "$home")"
              chown ${toString (uidOf name)}:users "$home"
              chmod 0700 "$home"
            '';
          };
        })
        // each (name: {
          name = "user@${toString (uidOf name)}";
          value = {
            overrideStrategy = "asDropin";
            restartIfChanged = false;
            requires = [ "dome-agent-home-${name}.service" ];
            after = [ "dome-agent-home-${name}.service" ];
          };
        });
      assertions = [
        {
          assertion = risky == [ ];
          message = "dome.agent.accounts: ${toString risky} could activate a system; use an account that is not an administrator or a trusted Nix user";
        }
      ];
    })
    (lib.mkIf cfg.agent.enable {
      users.users.${cfg.user} = {
        linger = true;
        openssh.authorizedKeys.keys = cfg.agent.authorizedKeys;
      };
      services.openssh = {
        enable = true;
        settings = {
          PasswordAuthentication = false;
          KbdInteractiveAuthentication = false;
          PermitRootLogin = "no";
        };
      };
      systemd.tmpfiles.rules = [ "d ${cfg.agent.workspace} 0750 ${cfg.user} users -" ];
      environment.systemPackages = [
        pkgs.gh
        pkgs.tmux
        pkgs.nodejs
        pkgs.python3
      ];
      documentation.enable = lib.mkDefault false;
    })
  ];
}
