local versions = 10
local namedPrefix = "name:v"
local path = require("lib.env").state .. "/hypr/versions.json"
local sticky = {}

local function read()
	local handle = io.open(path, "r")

	if not handle then return nil end

	local body = handle:read("*a")
	handle:close()

	return body
end

local written = read()

local function save()
	local parts = {}

	for slot, version in pairs(sticky) do
		if version > 1 then
			parts[#parts + 1] = '"' .. slot .. '":' .. version
		end
	end

	local body = "{" .. table.concat(parts, ",") .. "}"

	if body == written then return end

	local handle = io.open(path, "w")

	if handle then
		handle:write(body)
		handle:close()
		written = body
	end
end

local function slotOf(name)
	local slot = tonumber(name or "")

	if slot then
		return slot, 1
	end

	local left, right = string.match(name or "", "^v(%d+)%.(%d+)$")

	if not left then
		return nil
	end

	return tonumber(left), tonumber(right)
end

local function target(slot, version)
	if version <= 1 then
		return slot
	end

	return namedPrefix .. slot .. "." .. version
end

local function wrap(version, delta)
	return (version - 1 + delta) % versions + 1
end

local function current()
	local workspace = hl.get_active_workspace()

	return slotOf(workspace and workspace.name)
end

local function jump(version)
	local slot, shown = current()

	if not slot or version < 1 or version > versions or version == shown then
		return
	end

	sticky[slot] = version
	save()
	hl.dispatch(hl.dsp.focus({ workspace = target(slot, version) }))
end

local function focusSlot(slot)
	local shown = current()

	if not slot or shown == slot then
		return
	end

	hl.dispatch(hl.dsp.focus({ workspace = slot }))
end

local function shiftSlot(delta)
	local slot = current()

	if not slot then
		return
	end

	local nextSlot = slot + delta

	if nextSlot < 1 or nextSlot > versions then
		return
	end

	focusSlot(nextSlot)
end

local function moveWindow(version)
	local slot = current()

	if slot then
		hl.dispatch(hl.dsp.window.move({ workspace = target(slot, version), follow = false }))
	end
end

local function step(delta)
	local slot, version = current()

	if slot then
		jump(wrap(version, delta))
	end
end

local function nameOf(workspace)
	if type(workspace) == "string" then
		return workspace
	end

	if type(workspace) == "number" then
		return tostring(workspace)
	end

	if workspace then
		return workspace.name and tostring(workspace.name)
	end

	return nil
end

local function landing(workspace)
	local slot, version = slotOf(nameOf(workspace))

	if not slot then
		return
	end

	if version > 1 then
		sticky[slot] = version
		save()
		return
	end

	local wanted = sticky[slot] or 1

	if wanted > 1 then
		hl.dispatch(hl.dsp.focus({ workspace = target(slot, wanted) }))
	end
end

local function visit(slot, version)
	local shownSlot, shown = current()

	if not slot or version < 1 or version > versions or (slot == shownSlot and version == shown) then
		return
	end

	sticky[slot] = version
	save()
	hl.dispatch(hl.dsp.focus({ workspace = target(slot, version) }))
end

if hl.on then
	hl.on("workspace.active", landing)
end

save()

return {
	versions = versions,
	slotOf = slotOf,
	target = target,
	wrap = wrap,
	jump = jump,
	step = step,
	focusSlot = focusSlot,
	shiftSlot = shiftSlot,
	moveWindow = moveWindow,
	landing = landing,
	visit = visit
}
