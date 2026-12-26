local env = require("lib.env")
local programs = require("session.programs")

local apps = {
    -- { "foot", "foot --server" },
    { "ghostty", "sh -c 'systemctl --user import-environment WAYLAND_DISPLAY HYPRLAND_INSTANCE_SIGNATURE && systemctl --user start app-com.mitchellh.ghostty.service'" },
    { "quickshell", programs.quickshell },
    { "polkit-gnome-au", "/usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1" },
}

local ok, chosen = pcall(dofile, env.state .. "/hypr/autostart.lua")
if ok and type(chosen) == "table" and not env.sandbox then
    for _, app in ipairs(chosen) do apps[#apps + 1] = app end
end

return apps
