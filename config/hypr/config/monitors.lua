local env = require("lib.env")

local ok, saved = pcall(dofile, env.state .. "/hypr/display.lua")
if not ok or type(saved) ~= "table" then saved = {} end

if type(saved.outputs) == "table" then
    for output, entry in pairs(saved.outputs) do
        hl.monitor({
            output   = output,
            mode     = entry.mode or "preferred",
            position = "auto",
            scale    = tostring(entry.scale or 1),
        })
    end
end

hl.monitor({
    output   = "",
    mode     = "preferred",
    position = "auto",
    scale    = "1",
})

hl.config({
    xwayland = {
        enabled            = not env.guest,
        force_zero_scaling = true,
    },
})

if env.sandbox then
  hl.monitor({ output = "", mode = "1536x864@60", position = "0x0", scale = "1" })
  hl.config({
    input = { resolve_binds_by_sym = true },
    misc  = { disable_watchdog_warning = true, enable_anr_dialog = false },
  })
end
