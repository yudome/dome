{ self, inputs }:
let
  system = "x86_64-linux";
  inherit (inputs.nixpkgs) lib;
  pkgs = import inputs.nixpkgs { inherit system; };

  platform = { config, ... }: {
    imports = [
      inputs.hjem.nixosModules.default
      inputs.nix-flatpak.nixosModules.nix-flatpak
      inputs.nix-index-database.nixosModules.nix-index
      inputs.nix-gaming.nixosModules.pipewireLowLatency
      ./modules
    ];
    dome.packages = lib.mapAttrs (_: lib.mkDefault) {
      dome = if config.dome.desktop.enable then self.packages.${system}.dome else self.packages.${system}.headless;
      inherit (self.packages.${system})
        malta
        oculus
        source
        nativelink
        ;
    };
    nix.registry.nixpkgs.flake = inputs.nixpkgs;
    nix.registry.dome.flake = self;
    dome.nixpkgs = inputs.nixpkgs;
  };

  editions = {
    dome = ./editions/human.nix;
    agent = ./editions/agent.nix;
  };

  system' =
    modules:
    lib.nixosSystem {
      modules = [
        platform
        { nixpkgs.hostPlatform = system; }
      ]
      ++ modules;
    };

  withModules = set: modules: lib.mapAttrs (_: item: system' ([ item ] ++ modules)) set;

  guests = withModules editions [ ./images/guest.nix ];
  templates = withModules (import ./templates) [ ./images/micro.nix ];
  installed = withModules editions [
    inputs.disko.nixosModules.disko
    ./images/disk.nix
  ];
  images = guests // templates;

  pc = system' [
    ./editions/human.nix
    inputs.disko.nixosModules.disko
    ./images/disk.nix
    inputs.nixos-hardware.nixosModules.common-cpu-intel-cpu-only
    inputs.nixos-hardware.nixosModules.common-pc-ssd
    ./hardware/kaby-lake-rtx3070.nix
  ];

  installer = lib.nixosSystem {
    modules = [
      "${inputs.nixpkgs}/nixos/modules/installer/cd-dvd/installation-cd-minimal.nix"
      ./images/installer.nix
      {
        nixpkgs.hostPlatform = system;
        environment.systemPackages = [ inputs.disko.packages.${system}.disko ];
        environment.etc."dome/flake".source = self;
      }
    ];
  };

  checks = import ./tests {
    inherit
      pkgs
      lib
      self
      platform
      system'
      editions
      guests
      templates
      installed
      pc
      ;
  };
in
{
  nixosModules = {
    default = platform;
  }
  // editions
  // {
    disk = {
      imports = [
        inputs.disko.nixosModules.disko
        ./images/disk.nix
      ];
    };
    kaby-lake-rtx3070 = ./hardware/kaby-lake-rtx3070.nix;
  };

  nixosConfigurations =
    lib.mapAttrs' (name: lib.nameValuePair "${name}-guest") images
    // installed
    // {
      inherit pc installer;
    };

  packages.${system} =
    lib.mapAttrs' (name: guest: lib.nameValuePair "${name}-image" guest.config.dome.guest.image) images
    // {
      installer-image = installer.config.system.build.isoImage;
    };

  checks.${system} = checks;
}
