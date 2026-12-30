{ lib, ... }:
{
  dome = {
    edition = "agent";
    agent.enable = lib.mkDefault true;
    malta.enable = lib.mkDefault true;
    development.enable = lib.mkDefault true;
    virtualization.enable = lib.mkDefault true;
  };
}
