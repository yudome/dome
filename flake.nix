{
  description = "Dome";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/08188e72276848880a783b2a36619fe3766f3173";
  };

  outputs =
    { self, nixpkgs }:
    let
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
      packages = each (ctx: import ./nix/packages.nix ctx);
      apps = each (ctx: import ./nix/apps.nix ctx);
      devShells = each (ctx: { default = import ./nix/devshell.nix ctx; });
    };
}
