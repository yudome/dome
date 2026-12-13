local FLOAT_SCALE = 0.7
local MOVE_SPEED = 2.5
local MOVE_MS = MOVE_SPEED * 100 + 80
local shrunk = {}
local moveTimer

local function animateMove()
    hl.animation({ leaf = "windowsMove", enabled = true, speed = MOVE_SPEED, bezier = "easeOutQuint" })
    if moveTimer and moveTimer:is_enabled() then
        moveTimer:set_timeout(MOVE_MS)
    else
        moveTimer = hl.timer(function()
            hl.animation({ leaf = "windowsMove", enabled = false })
        end, { timeout = MOVE_MS, type = "oneshot" })
    end
end

local function floatToggle()
    local win = hl.get_active_window()
    if not win or not win.mapped then return end

    animateMove()

    if win.floating then
        hl.dispatch(hl.dsp.window.float({ action = "unset" }))
        return
    end

    local tiledW, tiledH = 0, 0
    if type(win.size) == "table" then
        tiledW, tiledH = win.size.x or 0, win.size.y or 0
    end
    hl.dispatch(hl.dsp.window.float({ action = "set" }))

    local fwin = hl.get_active_window()
    if fwin and type(fwin.size) == "table" and tiledW > 0
       and not shrunk[win.address]
       and (fwin.size.x or 0) >= tiledW * 0.95 then
        shrunk[win.address] = true
        hl.dispatch(hl.dsp.window.resize({ x = math.floor(tiledW * FLOAT_SCALE), y = math.floor(tiledH * FLOAT_SCALE) }))
        hl.dispatch(hl.dsp.window.center())
    end
end

local CASCADE_STEP = 40

local function cascadeTo(win, last)
    local monitor = win.monitor
    local size = type(win.size) == "table" and win.size or nil
    local at = type(last.at) == "table" and last.at or nil
    if not monitor or not size then return end

    local right = monitor.x + monitor.width / monitor.scale
    local bottom = monitor.y + monitor.height / monitor.scale
    local x = (at and at.x or monitor.x) + CASCADE_STEP
    local y = (at and at.y or monitor.y) + CASCADE_STEP

    if x + (size.x or 0) > right or y + (size.y or 0) > bottom then
        x, y = monitor.x + CASCADE_STEP, monitor.y + CASCADE_STEP
    end

    hl.dispatch(hl.dsp.window.move({ x = math.floor(x), y = math.floor(y) }))
end

local function followFloat(win)
    local last = hl.get_last_window()
    if not last or last.address == win.address or not last.floating or win.floating then return end

    hl.dispatch(hl.dsp.window.float({ window = "address:" .. win.address }))
    cascadeTo(hl.get_window("address:" .. win.address) or win, last)
end

hl.on("window.open", followFloat)

hl.on("window.active", function ()
    hl.dispatch(hl.dsp.window.bring_to_top())
end)

local windowDrag = hl.bind("SUPER + mouse:272", hl.dsp.window.drag(), { mouse = true })

local function launcherDrag(open)
    windowDrag:set_enabled(not open)
end

local function focusFirst()
    for _, win in ipairs(hl.get_windows()) do
        if win.class ~= "qemu" and win.mapped then
            hl.dispatch(hl.dsp.focus({ window = win }))
            return
        end
    end

    hl.dispatch(hl.dsp.focus({ workspace = 1 }))
end

return {
    floatToggle = floatToggle,
    focusFirst = focusFirst,
    launcherDrag = launcherDrag,
}
