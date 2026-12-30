local script = arg and arg[0] or "tests/hypr/versions.lua"
local root = string.match(script, "^(.*)/tests/hypr/[^/]*$") or "."
local tmp = os.tmpname()

package.path = root .. "/config/hypr/?.lua;" .. package.path

os.remove(tmp)
os.execute("mkdir -p '" .. tmp .. "/yudae/hypr'")

package.preload["lib.env"] = function ()
    return { repo = root, guest = false, sandbox = false, state = tmp .. "/yudae" }
end

local env = dofile(root .. "/config/hypr/lib/env.lua")
assert(type(env.repo) == "string", "lib.env exposes the repo")
assert(type(env.state) == "string", "lib.env exposes the state dir")
assert(type(env.guest) == "boolean" and type(env.sandbox) == "boolean", "lib.env exposes guest and sandbox")

local dispatched = {}
local events = {}
local state = { name = "4" }

local function noop()
    return setmetatable({}, {
        __index = function (self, key)
            local value = noop()
            rawset(self, key, value)
            return value
        end,
        __call = function () return {} end,
    })
end

hl = noop()
hl.dsp.focus = function (selector) return selector end
hl.dsp.window.move = function (selector) return selector end
hl.get_active_workspace = function () return { name = state.name } end
hl.dispatch = function (dispatcher) dispatched[#dispatched + 1] = dispatcher and dispatcher.workspace end
hl.on = function (event, callback) events[event] = callback end

local entry = assert(io.open(root .. "/config/hypr/hyprland.lua", "r"))
local modules = 0

for line in entry:lines() do
    local name = string.match(line, '^require%("([^"]+)"%)$')
    if name then
        local ok, err = pcall(require, name)
        assert(ok, name .. ": " .. tostring(err))
        modules = modules + 1
    end
end

entry:close()
assert(loadfile(root .. "/config/hypr/hyprland.lua"), "hyprland.lua parses")
assert(modules > 0, "hyprland.lua requires modules")

local function persisted()
    local handle = assert(io.open(tmp .. "/yudae/hypr/versions.json", "r"))
    local body = handle:read("*a")
    handle:close()
    return body
end

assert(persisted() == "{}", "a load with no held versions writes an empty map")

local versions = require("binds.versions")

assert(type(events["workspace.active"]) == "function", "versions listen for the workspace you land on")

local function last()
    return dispatched[#dispatched]
end

assert(versions.target(4, 1) == 4, "the base version is the plain workspace")
assert(versions.target(4, 2) == "name:v4.2", "a version is the named workspace of its slot")
assert(select(1, versions.slotOf("v12.10")) == 12, "a version name recovers the slot")
assert(select(2, versions.slotOf("v12.10")) == 10, "a version name recovers the version")
assert(select(1, versions.slotOf("7")) == 7, "a plain workspace is the base version")
assert(versions.slotOf("special:magic") == nil, "an unrelated workspace has no versions")
assert(versions.wrap(10, 1) == 1, "stepping past the last version wraps to the first")
assert(versions.wrap(1, -1) == 10, "stepping below the first version wraps to the last")
assert(versions.wrap(5, 1) == 6, "a step in the middle just moves")

state.name = "v4.3"
versions.step(1)
assert(last() == "name:v4.4", "stepping up goes to the next version of the focused slot")

state.name = "v4.3"
versions.step(-1)
assert(last() == "name:v4.2", "stepping down goes to the previous version")

state.name = "v4.2"
versions.step(-1)
assert(last() == 4, "stepping below the first version lands on the base workspace")

state.name = "v4.2"
versions.jump(1)
assert(last() == 4, "jumping to the base version lands on the base workspace")

state.name = "5"
versions.jump(5)
assert(last() == "name:v5.5", "jumping from a plain workspace keeps its slot")

state.name = "v9.10"
calls = #dispatched
versions.jump(10)
assert(#dispatched == calls, "jumping to the version already shown does nothing")

state.name = "9"
calls = #dispatched
versions.jump(1)
assert(#dispatched == calls, "jumping to the base version already shown does nothing")

state.name = "special:magic"
local count = #dispatched
versions.jump(5)
versions.step(1)
assert(#dispatched == count, "a workspace of its own has no versions")

state.name = "4"
local before = #dispatched
versions.focusSlot(4)
assert(#dispatched == before, "focusing the slot already shown does nothing")

state.name = "4"
versions.focusSlot(7)
assert(last() == 7, "focusing another slot lands on it")

state.name = "3"
before = #dispatched
versions.shiftSlot(-1)
assert(#dispatched == before + 1 and last() == 2, "shifting down lands on the previous slot")

state.name = "1"
before = #dispatched
versions.shiftSlot(-1)
assert(#dispatched == before, "shifting before the first slot does nothing")

state.name = "10"
before = #dispatched
versions.shiftSlot(1)
assert(#dispatched == before, "shifting past the last slot does nothing")

state.name = "v5.2"
versions.moveWindow(3)
assert(last() == "name:v5.3", "moving a window sends it to that version of the slot")

state.name = "special:magic"
before = #dispatched
versions.moveWindow(3)
assert(#dispatched == before, "moving a window from an unrelated workspace does nothing")

state.name = "v6.3"
local calls = #dispatched
versions.landing({ name = "v6.3", id = -1 })
assert(#dispatched == calls, "a versioned landing only remembers the version it holds")

state.name = "6"
calls = #dispatched
versions.landing("6")
assert(#dispatched == calls + 1 and last() == "name:v6.3", "returning to a slot lands on the version it held")

state.name = "v6.3"
versions.jump(1)
assert(last() == 6, "jumping to the base version lands on the base workspace")

state.name = "6"
calls = #dispatched
versions.landing("6")
assert(#dispatched == calls, "the base version picked by hand is not yanked back")

calls = #dispatched
versions.landing("8")
assert(#dispatched == calls, "a slot that never held a version stays on the base one")

state.name = "v8.5"
calls = #dispatched
versions.visit(8, 5)
assert(#dispatched == calls, "visiting the version already shown does nothing")

state.name = "v8.5"
calls = #dispatched
versions.visit(8, 4)
assert(#dispatched == calls + 1 and last() == "name:v8.4", "visiting another version focuses it")

state.name = "8"
calls = #dispatched
versions.landing("8")
assert(#dispatched == calls + 1 and last() == "name:v8.4", "a visited slot returns to the version it was visited on")

state.name = "v8.4"
calls = #dispatched
versions.visit(8, 1)
assert(#dispatched == calls + 1 and last() == 8, "visiting the base version lands on the plain workspace")

state.name = "8"
calls = #dispatched
versions.landing("8")
assert(#dispatched == calls, "the visited base version is not yanked back")

for _, target in ipairs(dispatched) do
    assert(target ~= "special:magic", "versions never touch an unrelated workspace")
end

assert(persisted() == '{"5":5}', "held versions are persisted next to the state dir")

os.execute("rm -rf '" .. tmp .. "'")
print("versions: ok")
