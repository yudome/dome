{ lib, ... }:
{
  dome.edition = "agent";
  dome.malta.enable = true;
  dome.performance.kernel = lib.mkDefault "stock";
}
