local packages = { "mpv", "ffmpeg", "sdl3", "pkgconf" }

local function has(cmd)
	return os.execv("sh", { "-c", "command -v " .. cmd .. " >/dev/null 2>&1" }, { try = true }) == 0
end

local function manager()
	if os.host() == "macosx" then
		if has("mt") then return { name = "mt", list = { "mt", "list" }, install = { "mt", "install" } } end
		if has("brew") then return { name = "brew", list = { "brew", "list", "--formula", "-1" }, install = { "brew", "install" } } end
		raise("no package manager: install malt (mt) or Homebrew first")
	end
	if has("pacman") then return { name = "pacman", install = { "sudo", "pacman", "-S", "--needed" } } end
	raise("no supported package manager: pacman is required on Linux")
end

local function installed(pm)
	local set = {}
	if pm.name == "pacman" then
		for _, name in ipairs(packages) do
			if os.execv("pacman", { "-Q", name }, { try = true, stdout = os.nuldev(), stderr = os.nuldev() }) == 0 then set[name] = true end
		end
		return set
	end
	local out = os.iorunv(pm.list[1], table.slice(pm.list, 2)) or ""
	for line in out:gmatch("[^\n]+") do
		set[line:match("^%s*(%S+)")] = true
	end
	return set
end

function zig_status()
	if not has("zig") then return nil end
	return (os.iorunv("zig", { "version" }) or ""):trim()
end

function main()
	local pm = manager()
	local have = installed(pm)
	local missing = {}
	for _, name in ipairs(packages) do
		if have[name] then print("ok       " .. name) else print("missing  " .. name); table.insert(missing, name) end
	end
	local zig = zig_status()
	if not zig then
		print("missing  zig 0.17 (not installed by setup)")
	elseif not zig:startswith("0.17") then
		print("wrong    zig " .. zig .. ", need 0.17 (not installed by setup)")
	else
		print("ok       zig " .. zig)
	end
	if #missing == 0 then
		print("nothing to install")
		return
	end
	local argv = table.join(pm.install, missing)
	io.write("install with `" .. table.concat(argv, " ") .. "`? [y/N] ")
	io.flush()
	local answer = (io.read() or ""):trim():lower()
	if answer ~= "y" and answer ~= "yes" then
		print("nothing installed")
		return
	end
	os.execv(argv[1], table.slice(argv, 2))
end
