{
  pkgs,
  lib,
  self,
  platform,
  system',
  editions,
  guests,
  templates,
  installed,
  pc,
}:
let
  evaluates =
    name: machine:
    pkgs.writeText "evaluates-${name}" (
      builtins.unsafeDiscardStringContext machine.config.system.build.toplevel.drvPath
    );
  bare = {
    fileSystems."/" = {
      device = "/dev/vda";
      fsType = "ext4";
    };
    boot.loader.grub.enable = false;
  };
  stubPackages = lib.genAttrs [ "dome" "oculus" "nativelink" ] (
    _: pkgs.writeShellScriptBin "yudaemond" "exec sleep infinity"
  ) // {
    source = pkgs.runCommand "dome-source" { passthru.runtime = [ ]; } ''
      mkdir -p $out/share/dome
      cp -r ${../../config} $out/share/dome/config
      cp -r ${../../settings} $out/share/dome/settings
    '';
  };
  gaming = system' [
    editions.dome
    bare
    {
      dome.features.gaming.enable = true;
    }
  ];
  refuses =
    name: machine:
    let
      accepted = m: (builtins.tryEval m.config.system.build.toplevel.drvPath).success;
    in
    if !(accepted (withManifest plain)) then
      throw "the plain manifest does not evaluate, so ${name} proves nothing"
    else if accepted machine then throw "${name} was accepted" else pkgs.writeText "refuses-${name}" "refused";
  withManifest =
    manifest:
    system' [
      editions.agent
      bare
      {
        dome.malta.manifest = builtins.toFile "malta.json" (builtins.toJSON manifest);
      }
    ];
  plain = {
    version = 1;
    packages = [ ];
    flatpaks = [ ];
    features = { };
  };
  rich = plain // {
    features = {
      desktop = true;
      "features.gaming" = true;
      "features.gaming.steam" = true;
      "features.flatpak" = true;
      "features.containers" = true;
      "performance.scheduler" = "scx_lavd";
      "performance.kernel" = "stock";
      development = false;
    };
  };
  switches =
    machine:
    map (path: lib.concatStringsSep "." ([ "features" ] ++ lib.init path)) (
      lib.collect lib.isList (
        lib.mapAttrsRecursiveCond (tree: !(lib.isOption tree)) (path: _: path) machine.options.dome.features
      )
    );
  needs = key: lib.concatMap (need: needs need ++ [ need ]) installed.dome.config.dome.catalog.${key}.requires;
  alone =
    key:
    system' [
      editions.dome
      bare
      {
        dome.malta.manifest = builtins.toFile "malta.json" (
          builtins.toJSON (plain // { features = lib.genAttrs ([ key ] ++ needs key) (_: true); })
        );
      }
    ];
in
lib.mapAttrs' (n: v: lib.nameValuePair "eval-${n}-guest" (evaluates "${n}-guest" v)) (guests // templates)
// lib.mapAttrs' (n: v: lib.nameValuePair "eval-${n}" (evaluates n v)) installed
// lib.listToAttrs (map (key:
  lib.nameValuePair "eval-${lib.replaceStrings [ "." ] [ "-" ] key}" (evaluates key (alone key))
) (switches installed.dome))
// {
  eval-pc = evaluates "pc" pc;
  eval-gaming = evaluates "gaming" gaming;
  eval-manifest = evaluates "manifest" (withManifest (plain // { packages = [ "hello" ]; }));
  eval-rich = evaluates "rich" (withManifest rich);
  eval-maintenance = evaluates "maintenance" (system' [
    editions.agent
    bare
    {
      dome.maintenance.preset = "development";
      dome.maintenance.installTools = false;
      nix.settings.min-free = 1024 * 1024 * 1024;
      nix.settings.max-free = 8 * 1024 * 1024 * 1024;
    }
  ]);
  eval-no-malta = evaluates "no-malta" (system' [
    editions.dome
    bare
    { dome.malta.enable = false; }
  ]);
  refuse-manifest-version = refuses "a newer manifest" (withManifest (plain // { version = 2; }));
  refuse-manifest-code = refuses "code in a package name" (
    withManifest (plain // { packages = [ "hello; rm" ]; })
  );
  refuse-manifest-unknown = refuses "a missing package" (
    withManifest (plain // { packages = [ "no-such-package-here" ]; })
  );
  refuse-manifest-feature = refuses "an unknown feature" (
    withManifest (plain // { features.nonsense = true; })
  );
  refuse-manifest-value = refuses "a feature that is not true or false" (
    withManifest (plain // { features."features.containers" = "yes"; })
  );
  refuse-feature-without-desktop = refuses "gaming without a desktop" (
    withManifest (plain // { features."features.gaming" = true; })
  );
  refuse-steam-without-gaming = refuses "steam without gaming" (
    withManifest (plain // { features."features.gaming.steam" = true; })
  );
  refuse-flatpak-without-feature = refuses "a Flathub app without the Flatpak feature" (
    withManifest (plain // { flatpaks = [ "org.gimp.GIMP" ]; })
  );
  refuse-agent-admin = refuses "an agent account that is an administrator" (system' [
    editions.agent
    bare
    {
      dome.agent.accounts = [ "helper" ];
      users.users.helper.extraGroups = [ "wheel" ];
    }
  ]);
  refuse-agent-trusted = refuses "an agent account that Nix trusts" (system' [
    editions.agent
    bare
    {
      dome.agent.accounts = [ "helper" ];
      nix.settings.trusted-users = [ "helper" ];
    }
  ]);

  editions =
    let
      has = machine: unit: machine.config.systemd.services ? ${unit};
      overridden = (installed.dome.extendModules {
        modules = [ {
          nix.settings.min-free = 1073741824;
          programs.nh.clean.dates = "daily";
          boot.loader.systemd-boot.configurationLimit = 8;
        } ];
      }).config;
      policy = builtins.fromJSON overridden.environment.etc."dome/maintenance.json".text;
      facts = {
        native-maintenance-overrides = policy.minFree == 1073741824 && policy.schedule == "daily" && policy.bootEntries == 8;
        agent-has-no-desktop-unit = lib.all (m: !(m.config.systemd.user.units ? "yudaemond.service")) [ installed.agent guests.agent ];
        agent-package-is-headless = installed.agent.config.dome.packages.dome == self.packages.x86_64-linux.headless;
        desktop-uses-packaged-daemon = installed.dome.config.systemd.user.services.yudaemond.serviceConfig.ExecStart == "${installed.dome.config.dome.packages.dome}/bin/yudaemond run";
        agent-has-no-greeter = !(has installed.agent "greetd");
        agent-has-no-desktop = !installed.agent.config.programs.hyprland.enable;
        agent-links-nothing = installed.agent.config.hjem.users.user.xdg.config.files == { };
        both-share-one-kernel = installed.agent.config.boot.kernelPackages.kernel == installed.dome.config.boot.kernelPackages.kernel;
        every-feature-is-in-the-catalog =
          lib.subtractLists (lib.attrNames installed.dome.config.dome.catalog) (switches installed.dome) == [ ];
        a-manifest-turns-a-feature-on = (withManifest (plain // { features."features.containers" = true; })).config.virtualisation.podman.enable;
        a-manifest-beats-the-edition = !(withManifest (plain // { features.development = false; })).config.programs.direnv.enable;
        off-leaves-nothing-behind = !(withManifest plain).config.virtualisation.podman.enable;
        off-removes-flatpak-service = !(withManifest plain).config.services.flatpak.enable;
        gaming-off-removes-steam =
          !(lib.any (p: lib.getName p == "steam") installed.dome.config.environment.systemPackages)
          && !installed.dome.config.programs.steam.enable;
        gaming-is-off-by-default = !installed.dome.config.programs.gamemode.enable;
        gaming-turns-on = gaming.config.programs.gamemode.enable;
        steam-needs-consent = !gaming.config.programs.steam.enable;
        the-pc-kernel-is-zen = lib.hasInfix "zen" (lib.getName pc.config.boot.kernelPackages.kernel);
        general-images-use-zen = lib.hasInfix "zen" (lib.getName installed.dome.config.boot.kernelPackages.kernel);
        a-stock-kernel-stays-bootable = installed.dome.config.specialisation ? stock-kernel;
        maintenance-has-one-gc = !installed.dome.config.nix.gc.automatic;
        maintenance-balanced-default = installed.dome.config.dome.maintenance.keepGenerations == 5 && installed.dome.config.dome.maintenance.keepDays == 14;
        maintenance-turns-off = !(withManifest (plain // { features.maintenance = false; })).config.programs.nh.clean.enable;
        every-edition-has-maintenance = lib.all (e: e.config.systemd.services ? nh-clean) (lib.attrValues installed);
      };
      broken = lib.attrNames (lib.filterAttrs (_: ok: !ok) facts);
    in
    if broken == [ ] then
      pkgs.writeText "editions" (lib.concatLines (lib.attrNames facts))
    else
      throw "editions: ${toString broken}";

  desktop-package = pkgs.runCommand "desktop-package" { } ''
    cd ${installed.dome.config.dome.packages.dome}
    test -x bin/dome-shell
    test -x bin/lupa
    test -x bin/dome-app
    test -s share/icons/hicolor/512x512/apps/dome.png
    grep -Fx 'Exec=dome-app %u' share/applications/dome.desktop
    cd ${installed.dome.config.dome.packages.oculus}
    test -x bin/oculus
    test -s share/icons/hicolor/scalable/apps/oculus.svg
    grep -Fx 'Exec=oculus %f' share/applications/oculus.desktop
    touch "$out"
  '';

  boot-agent = import ./boot.nix {
    inherit pkgs platform;
    edition = editions.agent;
  };

  boot-try = import ./try.nix {
    inherit pkgs system' stubPackages;
    edition = editions.dome;
  };

  boot-home = import ./home.nix {
    inherit pkgs platform stubPackages;
    edition = editions.dome;
  };
}
