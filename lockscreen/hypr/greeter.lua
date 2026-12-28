local repo = os.getenv("DOTFILES_REPO") or ((os.getenv("HOME") or "") .. "/dotfiles")
package.path = repo .. "/hypr/?.lua;" .. package.path

require("config.monitors")
require("config.envs")
require("config.input")

hl.config({
    general = {
        gaps_in     = 0,
        gaps_out    = 0,
        border_size = 0,
    },

    decoration = {
        shadow = { enabled = false },
        blur   = { enabled = false },
    },

    animations = {
        enabled = false,
    },

    misc = {
        force_default_wallpaper  = 0,
        disable_hyprland_logo    = true,
        disable_splash_rendering = true,
        background_color         = 0xff000000,
    },
})

local log = (os.getenv("HOME") or "/tmp") .. "/greeter.log"
local shell = os.getenv("DOME_SHELL")
for _, dir in ipairs({ "/target/bin", "/target/release/bin" }) do
  local file = not shell and io.open(repo .. dir .. "/desktop/shell/dome-shell")
  if file then
    file:close()
    shell = repo .. dir .. "/desktop/shell/dome-shell"
  end
end
local greeter = (shell or "dome-shell") .. " greeter"

hl.on("hyprland.start", function ()
  hl.exec_cmd("sh -c '" .. greeter .. " >" .. log .. " 2>&1; hyprctl dispatch \"hl.dsp.exit()\"'")
end)
