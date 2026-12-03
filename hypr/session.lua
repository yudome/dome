local autostart = require("autostart")
local sandbox = require("guest").sandbox

local ok, prefs = pcall(dofile, require("paths").cache .. "/settings.lua")
if not ok or type(prefs) ~= "table" then prefs = {} end

local function once(name, cmd)
  hl.exec_cmd("pgrep -x " .. name .. " >/dev/null || " .. cmd .. " &")
end

if sandbox then
  hl.monitor({ output = "", mode = "1536x864@60", position = "0x0", scale = "1" })
  hl.config({
    input = { resolve_binds_by_sym = true },
    misc  = { disable_watchdog_warning = true, enable_anr_dialog = false },
  })
end

hl.on("hyprland.start", function ()
  if sandbox then
    hl.exec_cmd("yudaemond run")
  else
    hl.exec_cmd("sh -c 'systemctl --user import-environment DISPLAY WAYLAND_DISPLAY HYPRLAND_INSTANCE_SIGNATURE XDG_CURRENT_DESKTOP __EGL_VENDOR_LIBRARY_FILENAMES QML_DISABLE_DISTANCEFIELD && systemctl --user restart yudaemond'")
  end

  for _, app in ipairs(autostart) do
    if not (sandbox and app[1] == "polkit-gnome-au") then once(app[1], app[2]) end
  end

end)

if prefs.wallpaper then
  hl.exec_cmd("sh -lc '~/dotfiles/vm/desktop'")
end
