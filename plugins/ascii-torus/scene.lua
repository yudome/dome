local ffi = require("ffi")
ffi.cdef [[
typedef struct { long sec, nsec; } scene_ts;
typedef struct { unsigned short rows, cols, xpixel, ypixel; } scene_win;
int clock_gettime(int, scene_ts *);
int nanosleep(const scene_ts *, scene_ts *);
int ioctl(int, unsigned long, ...);
]]
local C = ffi.C
local ts, win = ffi.new("scene_ts"), ffi.new("scene_win")
local floor, ceil, sin, cos, min, max, pi = math.floor, math.ceil, math.sin, math.cos, math.min, math.max, math.pi
local MONOTONIC, RAW = 1, 4

local function now(id)
	C.clock_gettime(id, ts)
	return tonumber(ts.sec) + tonumber(ts.nsec) * 1e-9
end

local function nap(s)
	if s <= 0 then return end
	ts.sec = floor(s)
	ts.nsec = (s - floor(s)) * 1e9
	C.nanosleep(ts, nil)
end

local function size()
	if C.ioctl(1, 0x5413, win) == 0 and win.cols > 0 then return win.cols, win.rows end
	return tonumber(os.getenv("COLUMNS")) or 80, tonumber(os.getenv("LINES")) or 24
end

local function int(x)
	return x >= 0 and floor(x) or ceil(x)
end

local RAMP = ".,-~:;=!*#$@"
local FPS = 30
local R1, R2, K2 = 1.0, 2.0, 5.0

local CH, COLORS = {}, {}
local STOPS = { { 0.0, { 40, 30, 110 } }, { 0.45, { 60, 140, 230 } }, { 0.8, { 120, 230, 255 } }, { 1.0, { 255, 255, 255 } } }
for i = 0, #RAMP - 1 do
	CH[i] = RAMP:sub(i + 1, i + 1)
	local u, rgb = i / (#RAMP - 1), STOPS[#STOPS][2]
	for s = 1, #STOPS - 1 do
		local a, b = STOPS[s], STOPS[s + 1]
		if u <= b[1] then
			local k = (u - a[1]) / (b[1] - a[1])
			rgb = {}
			for c = 1, 3 do rgb[c] = int(a[2][c] + (b[2][c] - a[2][c]) * k) end
			break
		end
	end
	COLORS[i] = string.format("\27[38;2;%d;%d;%dm", rgb[1], rgb[2], rgb[3])
end

local function render(t, cols, rows)
	local a, b = t * 0.9, t * 0.45
	local ca, sa, cb, sb = cos(a), sin(a), cos(b), sin(b)
	local scale = min(cols, rows * 2) * 0.42
	local k1 = scale * K2 / (R1 + R2) / 1.25
	local depth, shade = {}, {}
	for i = 1, cols * rows do
		depth[i] = 0.0
		shade[i] = -1
	end
	local rings = max(90, int(scale * 2.2))
	local turns = max(240, int(scale * 6))
	local cps, sps = {}, {}
	for j = 0, turns - 1 do
		local phi = 2 * pi * j / turns
		cps[j], sps[j] = cos(phi), sin(phi)
	end
	for i = 0, rings - 1 do
		local theta = 2 * pi * i / rings
		local ct, st = cos(theta), sin(theta)
		local cx, cy = R2 + R1 * ct, R1 * st
		for j = 0, turns - 1 do
			local cp, sp = cps[j], sps[j]
			local x = cx * (cb * cp + sa * sb * sp) - cy * ca * sb
			local y = cx * (sb * cp - sa * cb * sp) + cy * ca * cb
			local z = K2 + ca * cx * sp + cy * sa
			local ooz = 1 / z
			local col = int(cols / 2 + k1 * ooz * x * 2 * 0.5)
			local row = int(rows / 2 - k1 * ooz * y * 0.5)
			if col >= 0 and col < cols and row >= 0 and row < rows then
				local light = cp * ct * sb - ca * ct * sp - sa * st + cb * (ca * st - ct * sa * sp)
				local at = row * cols + col + 1
				if ooz > depth[at] then
					depth[at] = ooz
					shade[at] = light > 0 and max(0, min(#RAMP - 1, int(light * 8))) or 0
				end
			end
		end
	end
	return shade
end

local function text(shade, cols, rows)
	local lines = {}
	for r = 0, rows - 1 do
		local line = {}
		for c = 1, cols do
			local v = shade[r * cols + c]
			line[c] = v >= 0 and CH[v] or " "
		end
		lines[r + 1] = (table.concat(line):gsub(" +$", ""))
	end
	return table.concat(lines, "\n")
end

local function ansi(shade, cols, rows)
	local out, n = { "\27[?2026h" }, 1
	for r = 0, rows - 1 do
		n = n + 1
		out[n] = "\27[" .. (r + 1) .. ";1H"
		local last = -2
		for c = 1, cols do
			local v = shade[r * cols + c]
			if v < 0 then
				n = n + 1
				out[n] = " "
			else
				if v ~= last then
					n = n + 1
					out[n] = COLORS[v]
					last = v
				end
				n = n + 1
				out[n] = CH[v]
			end
		end
	end
	out[n + 1] = "\27[?2026l"
	return table.concat(out)
end

local fixed = tonumber(os.getenv("SCENE_T") or "")
if arg[1] == "--text" then
	local cols, rows = size()
	print(text(render(fixed or 0, cols, rows), cols, rows))
	return
end

io.stdout:setvbuf("full")
io.write("\27[?1049h\27[?25l\27[2J")
local ok, err = pcall(function()
	local start, shown = now(MONOTONIC), nil
	while true do
		local begun = now(RAW)
		local cols, rows = size()
		local shape = cols * 65536 + rows
		if not fixed or shape ~= shown then
			shown = shape
			io.write(ansi(render(fixed or now(MONOTONIC) - start, cols, rows), cols, rows))
			io.flush()
		end
		nap(1 / FPS - (now(RAW) - begun))
	end
end)
io.write("\27[0m\27[?25h\27[?1049l")
io.flush()
if not ok then
	io.stderr:write(tostring(err), "\n")
	os.exit(1)
end
