{
  description = "Dome";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/08188e72276848880a783b2a36619fe3766f3173";
    hjem = {
      url = "github:feel-co/hjem/04b767d09f57e95ecda5f7d789286d321f0f353c";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    disko = {
      url = "github:nix-community/disko";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    nix-index-database = {
      url = "github:nix-community/nix-index-database";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    nix-gaming = {
      url = "github:fufexan/nix-gaming";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    nix-flatpak.url = "github:gmodena/nix-flatpak";
    nixos-hardware.url = "github:NixOS/nixos-hardware";
  };

  outputs =
    { self, nixpkgs, ... }@inputs:
    let
      nixos = import ./nix/nixos.nix { inherit self inputs; };
      systems = [
        "x86_64-linux"
        "aarch64-darwin"
      ];
      each =
        f:
        nixpkgs.lib.genAttrs systems (
          system:
          let
            pkgs = import nixpkgs { inherit system; };
            lib = nixpkgs.lib;
            ctx = import ./nix/context.nix { inherit self pkgs lib; };
          in
          f ctx
        );
    in
    {
      inherit (nixos) nixosModules nixosConfigurations checks;
      packages = nixpkgs.lib.recursiveUpdate (each (ctx: import ./nix/packages.nix ctx)) nixos.packages;
      apps = each (ctx: import ./nix/apps.nix ctx);
      devShells = each (ctx: { default = import ./nix/devshell.nix ctx; });
    };
}
