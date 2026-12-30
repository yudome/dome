local env = require("lib.env")
local programs = require("session.programs")
local find = require("lib.find")

local apps = {
    -- { "foot", "foot --server" },
    { "ghostty", "sh -c 'systemctl --user import-environment WAYLAND_DISPLAY HYPRLAND_INSTANCE_SIGNATURE && systemctl --user start app-com.mitchellh.ghostty.service'" },
    { "dome-shell", programs.shell },
}

local agent = find.program("polkit-gnome-authentication-agent-1", {
    "/run/current-system/sw/libexec/polkit-gnome-authentication-agent-1",
    "/usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1",
})
if agent then apps[#apps + 1] = { "polkit-gnome-au", agent } end

local ok, chosen = pcall(dofile, env.state .. "/hypr/autostart.lua")
if ok and type(chosen) == "table" and not env.sandbox then
    for _, app in ipairs(chosen) do apps[#apps + 1] = app end
end

return apps
