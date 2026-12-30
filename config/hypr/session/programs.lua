local env = require("lib.env")

local ok, chosen = pcall(dofile, env.state .. "/hypr/programs.lua")
if not ok or type(chosen) ~= "table" then chosen = {} end

local programs = {
    terminal       = "ghostty +new-window",
    fileManager    = "nautilus",
    browser        = "helium-browser",
    session        = "command -v hyprshutdown >/dev/null 2>&1 && hyprshutdown || hyprctl dispatch 'hl.dsp.exit()'",
    shell          = (env.guest and env.repo .. "/target/bin/desktop/shell/" or "") .. "dome-shell",
}

for _, role in ipairs({ "terminal", "fileManager", "browser" }) do
    if type(chosen[role]) == "string" then programs[role] = chosen[role] end
end

return programs
