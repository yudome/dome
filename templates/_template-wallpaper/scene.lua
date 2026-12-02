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
local floor, sin, cos = math.floor, math.sin, math.cos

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

local RAMP = " .:-=+*#%@"
local FPS = 30

io.stdout:setvbuf("full")
io.write("\27[?1049h\27[?25l\27[2J")
local ok, err = pcall(function()
	local start = now(1)
	while true do
		local begun = now(4)
		local cols, rows = size()
		local t = now(1) - start
		local out, n = { "\27[?2026h" }, 1
		for r = 0, rows - 1 do
			n = n + 1
			out[n] = "\27[" .. (r + 1) .. ";1H"
			for c = 0, cols - 1 do
				local v = 0.5 + 0.5 * sin(c * 0.12 + t * 2) * cos(r * 0.25 - t)
				local level = floor(v * (#RAMP - 1))
				n = n + 1
				out[n] = string.format("\27[38;2;%d;%d;255m%s", 40 + level * 20, 60 + level * 18, RAMP:sub(level + 1, level + 1))
			end
		end
		out[n + 1] = "\27[?2026l"
		io.write(table.concat(out))
		io.flush()
		nap(1 / FPS - (now(4) - begun))
	end
end)
io.write("\27[0m\27[?25h\27[?1049l")
io.flush()
if not ok then
	io.stderr:write(tostring(err), "\n")
	os.exit(1)
end
