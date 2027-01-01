local programs = require("session.programs")
local actions = require("binds.actions")
local focus = require("binds.focus")
local versions = require("binds.versions")
local shell = require("lib.shell")
local mainMod = "SUPER"

for slot = 1, 10 do
    local key = tostring(slot % 10)
    hl.bind(mainMod .. " + " .. key, function() versions.focusSlot(slot) end)
    hl.bind(mainMod .. " + SHIFT + " .. key, hl.dsp.window.move({ workspace = slot, follow = false }))
    hl.bind("CTRL + ALT + " .. key, function() versions.moveWindow(slot) end)
    hl.bind("ALT + SHIFT + " .. key, function() versions.jump(slot) end)
end

hl.bind("ALT + SHIFT + mouse_down", function() versions.step(1) end)
hl.bind("ALT + SHIFT + mouse_up",   function() versions.step(-1) end)
hl.bind("ALT + mouse_down",         function() versions.step(1) end)
hl.bind("ALT + mouse_up",           function() versions.step(-1) end)

hl.bind(mainMod .. " + RETURN", hl.dsp.exec_cmd(programs.terminal))
hl.bind(mainMod .. " + W",      hl.dsp.window.close(), { repeating = true, dont_inhibit = true })
hl.bind("F11",                  hl.dsp.window.fullscreen())
hl.bind("SUPER + ALT + ESCAPE", actions.focusFirst, { dont_inhibit = true })
hl.bind(mainMod .. " + E",         hl.dsp.exec_cmd(programs.browser))
hl.bind(mainMod .. " + SHIFT + E", hl.dsp.exec_cmd(programs.fileManager))
hl.bind(mainMod .. " + SPACE", actions.floatToggle)
hl.bind(mainMod .. " + K", shell("lupa"))
hl.bind(mainMod .. " + SHIFT + SPACE", hl.dsp.exec_cmd("yudae call lupa listen toggle"))
hl.bind(mainMod .. " + SHIFT + D", hl.dsp.exec_cmd("yudae call speech listen dictation toggle"))
hl.bind(mainMod .. " + ESCAPE", hl.dsp.exec_cmd("yudae call lupa stop"))
hl.bind("ALT + SPACE",         shell("launcher"))
hl.bind(mainMod .. " + B",     shell("clipboard"))
hl.bind(mainMod .. " + TAB",   shell("windows"), { repeating = true })
hl.bind(mainMod .. " + D",     hl.dsp.layout("togglesplit"))

hl.bind(mainMod .. " + CTRL + ALT + right", hl.dsp.window.resize({ x = 40, y = 0, relative = true }),  { repeating = true })
hl.bind(mainMod .. " + CTRL + ALT + left",  hl.dsp.window.resize({ x = -40, y = 0, relative = true }), { repeating = true })
hl.bind(mainMod .. " + CTRL + ALT + up",    hl.dsp.window.resize({ x = 0, y = 40, relative = true }),  { repeating = true })
hl.bind(mainMod .. " + CTRL + ALT + down",  hl.dsp.window.resize({ x = 0, y = -40, relative = true }), { repeating = true })

local panels = {
    Z = "cpu", X = "memory", C = "volume", A = "calendar", H = "weather", O = "notifications",
    F = "power", F4 = "powerMenu", G = "contributions", T = "tray", V = "network", ["SHIFT + H"] = "bareBar",
}
for key, panel in pairs(panels) do hl.bind(mainMod .. " + " .. key, shell(panel)) end

hl.bind(mainMod .. " + left",  focus.step("left"))
hl.bind(mainMod .. " + right", focus.step("right"))
hl.bind(mainMod .. " + up",    focus.step("up"))
hl.bind(mainMod .. " + down",  focus.step("down"))

hl.bind(mainMod .. " + ALT + left",  hl.dsp.window.move({ direction = "left" }))
hl.bind(mainMod .. " + ALT + right", hl.dsp.window.move({ direction = "right" }))
hl.bind(mainMod .. " + ALT + up",    focus.move("up"))
hl.bind(mainMod .. " + ALT + down",  focus.move("down"))

hl.bind(mainMod .. " + mouse_down", function() versions.shiftSlot(1) end)
hl.bind(mainMod .. " + mouse_up",   function() versions.shiftSlot(-1) end)
hl.bind(mainMod .. " + mouse:273",  hl.dsp.window.resize(), { mouse = true })

hl.bind("PRINT",         hl.dsp.exec_cmd("yudae shot region"))
hl.bind("SHIFT + PRINT", hl.dsp.exec_cmd("yudae shot full"))
hl.bind(mainMod .. " + SHIFT + R", hl.dsp.exec_cmd("yudae shot ocr"))

hl.bind("XF86AudioRaiseVolume", hl.dsp.exec_cmd("yudae call audio step 0.1"),  { locked = true, repeating = true })
hl.bind("XF86AudioLowerVolume", hl.dsp.exec_cmd("yudae call audio step -0.1"), { locked = true, repeating = true })
hl.bind("XF86AudioMute",        hl.dsp.exec_cmd("wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle"),     { locked = true, repeating = true })
hl.bind("XF86AudioMicMute",     hl.dsp.exec_cmd("wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle"),   { locked = true, repeating = true })
hl.bind("XF86AudioNext",  shell("mediaNext"),      { locked = true })
hl.bind("XF86AudioPause", shell("mediaPlayPause"), { locked = true })
hl.bind("XF86AudioPlay",  shell("mediaPlayPause"), { locked = true })
hl.bind("XF86AudioPrev",  shell("mediaPrevious"),  { locked = true })
