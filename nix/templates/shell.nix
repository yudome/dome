{ lib, ... }:
{
  dome.edition = "agent";
  dome.performance.kernel = lib.mkDefault "stock";
}
