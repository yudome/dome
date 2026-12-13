local env = require("lib.env")
local autostart = require("session.autostart")

local function once(name, cmd)
  hl.exec_cmd("pgrep -x " .. name .. " >/dev/null || " .. cmd .. " &")
end

hl.on("hyprland.start", function ()
  if env.sandbox then
    hl.exec_cmd("yudaemond run")
  else
    hl.exec_cmd("sh -c 'systemctl --user import-environment DISPLAY WAYLAND_DISPLAY HYPRLAND_INSTANCE_SIGNATURE XDG_CURRENT_DESKTOP __EGL_VENDOR_LIBRARY_FILENAMES QML_DISABLE_DISTANCEFIELD && systemctl --user restart yudaemond'")
  end

  for _, app in ipairs(autostart) do
    if not (env.sandbox and app[1] == "polkit-gnome-au") then once(app[1], app[2]) end
  end

end)

if env.guest then
  hl.exec_cmd("sh -lc '" .. env.repo .. "/vm/desktop'")
end
