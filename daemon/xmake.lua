-- yudaemond, headless daemon, zig tests, index and cover tools

local dir = os.scriptdir()
local root = path.directory(dir)
local build = path.join(root, "build")
local bench = path.join(root, ".bench")
local out = path.join(build, "bin")
local libout = path.join(build, "lib", "yudae")
local cache = path.join(build, has_config("headless") and "zig-cache-headless" or "zig-cache")
local cap = tonumber(os.getenv("YUDA_BUILD_CACHE_MB") or "300")
local bench_log = path.join(bench, "build.jsonl")

local deps = path.join(build, "deps")
local gen = path.join(deps, "gen")

local includes = {
	"-I" .. path.join(dir, "src", "c"),
	"-I" .. deps,
	"-I" .. gen,
	"-I/usr/include/polkit-1",
	"-I/usr/include/glib-2.0",
	"-I/usr/include/gio-unix-2.0",
	"-I/usr/lib/glib-2.0/include",
	"-I/usr/include/pipewire-0.3",
	"-I/usr/include/spa-0.2",
	"-I/usr/include/freetype2",
}

local links = {
	"-lc", "-lm", "-lsystemd", "-lpolkit-gobject-1", "-lgio-2.0", "-lgobject-2.0", "-lglib-2.0",
	"-lwayland-client", "-lwayland-egl", "-lEGL", "-lGLESv2", "-lturbojpeg", "-lwebp",
	"-lavformat", "-lavcodec", "-lavutil", "-lswscale", "-lswresample", "-lpipewire-0.3", "-lghostty-vt",
	"-lfreetype", "-lxkbcommon",
}

-- pinned sources the daemon compiles: fetched once into build/deps (gitignored)
local fetched = {
	{ "wuffs-v0.4.c", "https://raw.githubusercontent.com/google/wuffs/v0.4.0-alpha.12/release/c/wuffs-v0.4.c", "458066457347bd6d9bc3c906aa8292bea4488577727569ddd9436fdd89d5f04d" },
	{ "wlr-layer-shell-unstable-v1.xml", "https://gitlab.freedesktop.org/wlroots/wlr-protocols/-/raw/a741f0ac5d655338a5100fc34bc8cec87d237346/unstable/wlr-layer-shell-unstable-v1.xml", "87e0b9c837aecd6977f76f3c47d73088b7159871f5d979dc1840f6cadb5e2ed8" },
	{ "wlr-virtual-pointer-unstable-v1.xml", "https://gitlab.freedesktop.org/wlroots/wlr-protocols/-/raw/a741f0ac5d655338a5100fc34bc8cec87d237346/unstable/wlr-virtual-pointer-unstable-v1.xml", "3ff6d540be0bc5228195bf072bde42117ea17945a5c2061add5d3cf97d6bb524" },
	{ "virtual-keyboard-unstable-v1.xml", "https://gitlab.freedesktop.org/wlroots/wlroots/-/raw/0.18.2/protocol/virtual-keyboard-unstable-v1.xml", "7ad7870003ecd592cae47dc19d277a609b7f18fd7b7be012623cf3225a7294f5" },
}

local protocols = {
	{ "wlr-layer-shell-unstable-v1", path.join(deps, "wlr-layer-shell-unstable-v1.xml") },
	{ "wlr-virtual-pointer-unstable-v1", path.join(deps, "wlr-virtual-pointer-unstable-v1.xml") },
	{ "virtual-keyboard-unstable-v1", path.join(deps, "virtual-keyboard-unstable-v1.xml") },
	{ "xdg-shell", "/usr/share/wayland-protocols/stable/xdg-shell/xdg-shell.xml" },
	{ "viewporter", "/usr/share/wayland-protocols/stable/viewporter/viewporter.xml" },
	{ "fractional-scale-v1", "/usr/share/wayland-protocols/staging/fractional-scale/fractional-scale-v1.xml" },
	{ "alpha-modifier-v1", "/usr/share/wayland-protocols/staging/alpha-modifier/alpha-modifier-v1.xml" },
	{ "ext-image-capture-source-v1", "/usr/share/wayland-protocols/staging/ext-image-capture-source/ext-image-capture-source-v1.xml" },
	{ "ext-image-copy-capture-v1", "/usr/share/wayland-protocols/staging/ext-image-copy-capture/ext-image-copy-capture-v1.xml" },
	{ "ext-foreign-toplevel-list-v1", "/usr/share/wayland-protocols/staging/ext-foreign-toplevel-list/ext-foreign-toplevel-list-v1.xml" },
	{ "ext-idle-notify-v1", "/usr/share/wayland-protocols/staging/ext-idle-notify/ext-idle-notify-v1.xml" },
	{ "cursor-shape-v1", "/usr/share/wayland-protocols/staging/cursor-shape/cursor-shape-v1.xml" },
	{ "tablet-unstable-v2", "/usr/share/wayland-protocols/unstable/tablet/tablet-unstable-v2.xml" },
}

local function c(name, flags)
	return { path.join(dir, "src", "c", name), flags or "-std=c11" }
end

local c_sources = {
	c("notifybus.c"),
	c("traybus.c"),
	c("polkit.c"),
	c("xdg.c"),
	c("wuffs.c", "-std=c11 -fno-sanitize=undefined"),
	c("imgdecode.c"),
	c("wl.c"),
	c("wallrender.c"),
	c("capture.c"),
	c("shotlayer.c"),
	c("glyphs.c"),
	c("glwin.c"),
	c("video.c"),
	c("settle.c"),
	c("stillpick.c"),
	c("audio.c", "-std=gnu11"),
	c("vinput.c"),
	c("idle.c"),
	c("term.c", "-std=gnu11"),
}
for _, protocol in ipairs(protocols) do
	table.insert(c_sources, { path.join(gen, protocol[1] .. "-protocol.c"), "-std=c11" })
end

local function add_c(argv)
	for _, source in ipairs(c_sources) do
		table.insert(argv, "-cflags")
		for flag in source[2]:gmatch("%S+") do table.insert(argv, flag) end
		table.insert(argv, "--")
		table.insert(argv, source[1])
	end
end

target("daemon-deps")
	set_kind("phony")
	set_default(false)
	on_build(function ()
		import("net.http")
		os.mkdir(gen)
		for _, dep in ipairs(fetched) do
			local file = path.join(deps, dep[1])
			if not (os.isfile(file) and hash.sha256(file) == dep[3]) then
				local tmp = file .. ".part"
				http.download(dep[2], tmp)
				if hash.sha256(tmp) ~= dep[3] then
					os.rm(tmp)
					raise("%s checksum mismatch", dep[1])
				end
				os.mv(tmp, file)
				print("fetched " .. file)
			end
		end
		for _, protocol in ipairs(protocols) do
			local header = path.join(gen, protocol[1] .. "-client-protocol.h")
			local code = path.join(gen, protocol[1] .. "-protocol.c")
			if not os.isfile(header) or not os.isfile(code) or os.mtime(protocol[2]) > os.mtime(code) then
				os.execv("wayland-scanner", { "client-header", protocol[2], header })
				os.execv("wayland-scanner", { "private-code", protocol[2], code })
			end
		end
	end)

local function optimize()
	return has_config("debug") and "-ODebug" or has_config("small") and "-OReleaseSmall" or "-OReleaseSafe"
end

local function zig_argv(root, emit, quick)
	local argv = { "build-exe", quick and "-ODebug" or optimize() }
	if not quick and not has_config("debug") then table.insert(argv, "-fstrip") end
	if quick or not has_config("llvm") then table.insert(argv, "-fno-llvm") end
	table.insert(argv, "--cache-dir")
	table.insert(argv, quick and cache .. "-sim" or cache)
	for _, list in ipairs({ includes, links }) do
		for _, flag in ipairs(list) do
			table.insert(argv, flag)
		end
	end
	table.insert(argv, "-femit-bin=" .. emit)
	table.insert(argv, root)
	return argv
end

local function size_mb(at)
	local total = 0
	for _, file in ipairs(os.files(path.join(at, "**"))) do
		total = total + (os.filesize(file) or 0)
	end
	return math.floor(total / (1024 * 1024))
end

target("launcher-index")
	set_kind("phony")
	set_default(false)
	on_build(function ()
		local asset = path.join(build, "assets", "launcher-index.bin.gz")
		if os.isfile(asset) then return end
		os.mkdir(out)
		local tool = path.join(out, "build-index")
		os.execv("zig", { "build-exe", optimize(), "--cache-dir", cache, "-femit-bin=" .. tool, path.join(dir, "src", "build_index.zig") })
		os.execv(tool, { asset })
	end)

target("theme-cover")
	set_kind("phony")
	set_default(false)
	on_build(function ()
		os.mkdir(out)
		local tool = path.join(out, "theme-cover")
		os.execv("zig", { "build-exe", optimize(), "--cache-dir", cache, "-femit-bin=" .. tool, path.join(dir, "src", "theme_cover.zig") })
	end)

local started, built = {}, {}

local function log_build(target)
	local binary, start = built[target:name()], started[target:name()]
	if not binary or not start then return end
	local cache_mb = size_mb(cache)
	local ms = os.mclock() - start
	local size = os.filesize(binary) or 0
	local line = string.format('{"at":%d,"ms":%d,"binary":%d,"cache_mb":%d,"out_mb":%d,"global_mb":%d}\n',
		os.time(), ms, size, cache_mb, size_mb(out), size_mb(path.join(os.getenv("HOME") or "", ".cache", "zig")))
	os.mkdir(bench)
	io.writefile(bench_log, (os.isfile(bench_log) and io.readfile(bench_log) or "") .. line)
	print(string.format("build %dms  binary %dB  cache %dMB", ms, size, cache_mb))
	if cap and cap > 0 and cache_mb > cap then
		for _, entry in ipairs({ "o", "h", "z", "tmp" }) do os.rm(path.join(cache, entry)) end
		print(string.format("pruned cache over %dMB", cap))
	end
end

local shim_src = path.join(dir, "src", "c", "clockshim.c")
local shim_out = path.join(libout, "yudae-clock.so")

local function shim_argv()
	return { "build-lib", "-dynamic", optimize(), "-lc", "-lm", "--cache-dir", cache, "-femit-bin=" .. shim_out, shim_src }
end

local function daemon_files(os, with_c)
	local files = {}
	for _, file in ipairs(os.files(path.join(dir, "src", "**"))) do
		if file ~= shim_src and (with_c or not file:find(path.join(dir, "src", "c") .. "/", 1, true)) then
			table.insert(files, file)
		end
	end
	if with_c then
		for _, file in ipairs(os.files(path.join(deps, "**"))) do table.insert(files, file) end
	end
	table.sort(files)
	return files
end

local function daemon_target(name, source, with_c, link_yudae, deps, quick)
	target(name)
		set_kind("phony")
		set_default(not quick)
		set_installdir(yudae_prefix())
		if deps then
			for _, dep in ipairs(deps) do add_deps(dep) end
		end
		before_build(function (target_)
			started[target_:name()] = os.mclock()
		end)
		local function build(target_)
			os.mkdir(out)
			local binary = path.join(out, name)
			local argv = zig_argv(path.join(dir, source), binary, quick)
			if with_c then add_c(argv) end
			if not quick and os.getenv("YUDA_ZIG_SERIAL") ~= "0" then table.insert(argv, 2, "-j1") end
			local fast = os.getenv("YUDA_FAST_BUILD") ~= "0"
			local common = fast and table.concat({
				os.iorunv("zig", { "version" }), os.getenv("ZIG_LIB_DIR") or "", os.getenv("PATH") or "",
				hash.sha256(path.join(dir, "xmake.lua")), hash.sha256(path.join(root, "xmake.lua")),
			}, "\n")
			local function compile(output, args, files)
				local stamp = path.join(cache, path.filename(output) .. ".inputs")
				local inputs
				if fast then
					local parts = { common, table.concat(args, "\n") }
					for _, file in ipairs(files) do
						table.insert(parts, file .. " " .. hash.sha256(file))
					end
					inputs = table.concat(parts, "\n") .. "\n"
					if not target_:is_rebuilt() and os.isfile(stamp) and os.isfile(output)
						and io.readfile(stamp) == inputs .. hash.sha256(output) then return end
				end
				os.rm(stamp)
				if fast and output == binary then os.rm(path.join(cache, "z")) end
				os.execv("zig", args)
				built[target_:name()] = binary
				if fast then
					os.mkdir(cache)
					io.writefile(stamp, inputs .. hash.sha256(output))
				end
			end
			compile(binary, argv, fast and daemon_files(os, with_c))
			if with_c then
				os.mkdir(libout)
				compile(shim_out, shim_argv(), { shim_src })
			end
		end
		on_build(build)
		if not quick then after_build(log_build) end
		before_install(function (target_)
			if os.getenv("YUDA_FAST_BUILD") ~= "0" then return build(target_) end
			local binary = path.join(out, name)
			local stamp = os.isfile(binary) and os.mtime(binary) or 0
			for _, file in ipairs(os.files(path.join(dir, "src", "**"))) do
				if os.mtime(file) > stamp then
					print("rebuilding stale " .. name)
					build(target_)
					return
				end
			end
		end)
		after_install(function (target_)
			local bindir = target_:installdir("bin")
			local link = path.join(bindir, "yudae")
			if link_yudae and os.isfile(link) and not os.islink(link) then
				raise("refused " .. link .. ": a real file is there")
			end
			os.mkdir(bindir)
			local tmp = path.join(bindir, name .. ".new")
			os.execv("install", { "-m", "0755", path.join(out, name), tmp })
			os.mv(tmp, path.join(bindir, name), { force = true })
			local shim = path.join(libout, "yudae-clock.so")
			if os.isfile(shim) then
				local libdir = path.join(target_:installdir(), "lib", "yudae")
				os.mkdir(libdir)
				os.execv("install", { "-m", "0755", shim, path.join(libdir, "yudae-clock.so.new") })
				os.mv(path.join(libdir, "yudae-clock.so.new"), path.join(libdir, "yudae-clock.so"), { force = true })
			end
			if link_yudae then
				os.rm(link)
				os.ln(path.join(bindir, name), link)
				print("installed " .. path.join(bindir, name) .. " and linked " .. link)
				local live = path.join(os.getenv("HOME"), ".local", "bin")
				if path.absolute(bindir) == live and os.execv(link, { "restart" }, { try = true }) ~= 0 then
					print("yudae restart failed; run it by hand")
				end
			end
		end)
end

if has_config("headless") then
	daemon_target("yudaemond-headless", "src/headless.zig", false, false)
else
	daemon_target("yudaemond", "src/main.zig", true, true, { "launcher-index", "daemon-deps" })
	daemon_target("yudaemond-sim", "src/main.zig", true, false, { "launcher-index", "daemon-deps" }, true)
end

target("daemon-tests")
	set_kind("phony")
	set_default(false)
	add_deps("daemon-deps")
	set_rundir(build)
	add_tests("zig")
	on_test(function ()
		local argv = { "test", optimize(), "-fno-llvm", "--cache-dir", cache }
		for _, list in ipairs({ includes, links }) do
			for _, flag in ipairs(list) do table.insert(argv, flag) end
		end
		table.insert(argv, path.join(dir, "src", "tests.zig"))
		add_c(argv)
		os.mkdir(libout)
		os.execv("zig", shim_argv())
		os.mkdir(build)
		os.execv("zig", argv, { curdir = build })
		return true
	end)

task("blame")
	set_category("action")
	set_menu {
		usage = "xmake blame [mem|cpu] [surface]",
		description = "rank shell surfaces by memory (default) or CPU above idle",
		options = {
			{ nil, "args", "vs", nil, "metric and optional surface name" },
		}
	}
	on_run(function ()
		import("core.base.option")
		local args = table.wrap(option.get("args") or {})
		local metric = args[1] or "mem"
		if (metric ~= "mem" and metric ~= "cpu") or #args > 2 then raise("usage: xmake blame [mem|cpu] [surface]") end
		local cmd = { "mem", metric == "cpu" and "cpu" or "blame", "--budget", path.join(root, "bench", "mem.json") }
		if args[2] then cmd[#cmd + 1] = args[2] end
		os.execv("xmake", { "build", "yudaemond" }, { curdir = root })
		os.execv(path.join(out, "yudaemond"), cmd, { curdir = root })
	end)

task("bench")
	set_category("action")
	set_menu {
		usage = "xmake bench [disk|files|wallpaper|mem [host]] [--seconds N]",
		description = "build, measure and gate the daemon",
		options = {
			{ nil, "args", "vs", nil, "bench arguments" },
			{ 's', "seconds", "kv", nil, "seconds to measure" },
			{ nil, "cold", "k", nil, "drop the page cache for disk" },
			{ nil, "real", "k", nil, "add $HOME for disk" },
			{ nil, "files", "kv", nil, "tiny file count for disk" },
		}
	}
	on_run(function ()
		import("daemon_bench").run(path.directory(dir), dir, out)
	end)

task("dead-code")
	set_category("action")
	set_menu {
		usage = "xmake dead-code [--strict]",
		description = "list Zig declarations nothing references",
		options = {
			{ nil, "strict", "k", nil, "fail when anything is unused" },
		}
	}
	on_run(function ()
		import("core.base.option")
		import("dead_code").run(path.directory(dir), dir, option.get("strict"))
	end)

target("fsd")
	set_kind("phony")
	set_default(false)
	after_install(function ()
		import("install").fsd(dir, out)
	end)

task("wallpaper-check")
	set_category("action")
	set_menu {
		usage = "xmake wallpaper-check [all|daemon|images|video|controls|fullscreen|still|outputs]",
		description = "check the wallpaper renderer on the live session; puts the wallpaper back after",
		options = {
			{ nil, "section", "v", "all", "which checks to run" },
		}
	}
	on_run(function ()
		import("core.base.option")
		import("wallpaper_check").run(path.directory(dir), option.get("section"))
	end)
