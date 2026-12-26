local env = require("lib.env")

local shell = env.guest and "shell-guest.qml" or "shell.qml"

local ok, chosen = pcall(dofile, env.state .. "/hypr/programs.lua")
if not ok or type(chosen) ~= "table" then chosen = {} end

local programs = {
    terminal       = "ghostty +new-window",
    fileManager    = "nautilus",
    browser        = "helium-browser",
    session        = "command -v hyprshutdown >/dev/null 2>&1 && hyprshutdown || hyprctl dispatch 'hl.dsp.exit()'",
    quickshell     = "sh -c 'ulimit -Sn 65536; unset QML_DISABLE_DISTANCEFIELD; export MALLOC_ARENA_MAX=2 MALLOC_TRIM_THRESHOLD_=65536 QSG_RENDER_LOOP=threaded QML_IMPORT_PATH=\"$HOME/.local/lib/yudae/qml:" .. env.repo .. "/shell/native/qml\"; exec quickshell -p " .. env.repo .. "/shell/" .. shell .. "'",
}

for _, role in ipairs({ "terminal", "fileManager", "browser" }) do
    if type(chosen[role]) == "string" then programs[role] = chosen[role] end
end

return programs
