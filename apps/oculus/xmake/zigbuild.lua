import("core.project.config")
import("setup")

local function dirs()
	local root = os.projectdir()
	local build = path.join(root, "build")
	return root, build, path.join(build, "zig-cache"), path.join(build, "gen")
end

function binary(release)
	local _, build = dirs()
	if release == nil then release = config.get("release") end
	return path.join(build, release and "release" or "bin", "oculus")
end

function check_zig()
	local version = setup.zig_status()
	if not version then raise("zig not found: install zig 0.17") end
	if not version:startswith("0.17") then raise("zig " .. version .. " found, oculus needs 0.17") end
end

function prefix_pkgconfig()
	local list = {}
	local function add(prefix)
		local dir = path.join(prefix, "lib", "pkgconfig")
		if os.isdir(dir) and not table.contains(list, dir) then table.insert(list, dir) end
	end
	if os.host() == "macosx" then
		if os.isdir("/opt/malt") then add("/opt/malt") end
		local brew = os.getenv("HOMEBREW_PREFIX")
		if brew then add(brew) end
		add("/opt/homebrew")
		add("/usr/local")
	end
	local current = os.getenv("PKG_CONFIG_PATH")
	if current and #current > 0 then table.insert(list, current) end
	return table.concat(list, ":")
end

local function pkg_flags()
	local mods = {
		{ "mpv", "mpv" }, { "sdl3", "SDL3" }, { "freetype2", "freetype", "freetype2" },
		{ "libavformat", "avformat" }, { "libavcodec", "avcodec" }, { "libavutil", "avutil" }, { "libswscale", "swscale" },
	}
	if os.host() == "linux" then
		table.insert(mods, { "libsystemd", "systemd" })
		table.insert(mods, { "fontconfig", "fontconfig" })
		table.insert(mods, { "opengl", "OpenGL" })
	end
	local envs = { PKG_CONFIG_PATH = prefix_pkgconfig() }
	local function var(mod, name)
		local value = try { function () return os.iorunv("pkg-config", { "--variable=" .. name, mod }, { envs = envs }) end }
		if not value or #value:trim() == 0 then raise("pkg-config could not find " .. mod .. ": run `xmake setup`") end
		return value:trim()
	end
	local libs, incs, seen = {}, {}, {}
	for _, mod in ipairs(mods) do
		local libdir = var(mod[1], "libdir")
		local incdir = var(mod[1], "includedir")
		if mod[3] then incdir = path.join(incdir, mod[3]) end
		if not seen["L" .. libdir] then seen["L" .. libdir] = true; table.insert(libs, "-L" .. libdir) end
		if not seen["I" .. incdir] then seen["I" .. incdir] = true; table.insert(incs, "-I" .. incdir) end
		table.insert(libs, "-l" .. mod[2])
	end
	if os.host() == "macosx" then
		table.join2(libs, { "-lobjc", "-framework", "Cocoa", "-framework", "MediaPlayer", "-framework", "OpenGL", "-framework", "CoreText", "-framework", "CoreFoundation", "-framework", "IOSurface", "-framework", "QuartzCore" })
	end
	return libs, incs
end

local function translate(incs)
	local root, _, cache, gen = dirs()
	local header = path.join(root, "src", "c.h")
	local out = path.join(gen, "c.zig")
	local stamp = path.join(gen, "c.stamp")
	local key = table.concat(incs, " ") .. "\n" .. io.readfile(header)
	if os.isfile(out) and os.isfile(stamp) and io.readfile(stamp) == key then return out end
	os.mkdir(gen)
	print("translating src/c.h")
	os.execv("zig", table.join({ "translate-c", "-lc", "--cache-dir", cache }, incs, { header }), { stdout = out .. ".part" })
	os.mv(out .. ".part", out)
	io.writefile(stamp, key)
	return out
end

local function argv(cmd, emit, release)
	local root, _, cache = dirs()
	local libs, incs = pkg_flags()
	local c = translate(incs)
	local list = { cmd, release and "-OReleaseSafe" or "-ODebug", "--cache-dir", cache, "-lc" }
	if release then table.insert(list, "-fstrip") else table.insert(list, "-fllvm") end
	table.join2(list, libs)
	if emit then table.insert(list, "-femit-bin=" .. emit) end
	table.join2(list, {
		"--dep", "assets", "--dep", "c", "-Mroot=" .. path.join(root, "src", cmd == "test" and "tests.zig" or "main.zig"),
		"-Massets=" .. path.join(root, "assets", "assets.zig"),
		"-Mc=" .. c,
	})
	return list
end

local function inputs(list)
	local root = os.projectdir()
	local parts = { table.concat(list, " ") }
	local files = table.join(os.files(path.join(root, "src", "**")), os.files(path.join(root, "assets", "**")))
	table.sort(files)
	for _, file in ipairs(files) do
		table.insert(parts, file .. " " .. hash.sha256(file))
	end
	return table.concat(parts, "\n")
end

function exe(release)
	check_zig()
	if release == nil then release = config.get("release") end
	local out = binary(release)
	local stamp = out .. ".inputs"
	local list = argv("build-exe", out, release)
	local key = inputs(list)
	if os.isfile(out) and os.isfile(stamp) and io.readfile(stamp) == key then
		print("oculus is up to date")
		return
	end
	os.mkdir(path.directory(out))
	os.tryrm(stamp)
	os.execv("zig", list, { curdir = os.projectdir() })
	io.writefile(stamp, key)
end

function test()
	check_zig()
	os.execv("zig", argv("test", nil, false), { curdir = os.projectdir() })
end

local function ffmpeg(args)
	os.execv("ffmpeg", table.join({ "-loglevel", "error", "-y" }, args))
end

function media()
	local _, build = dirs()
	local root = path.join(build, "testmedia")
	local stamp = path.join(root, ".done-2")
	if os.isfile(stamp) then return root end
	os.tryrm(root)
	local video, music, plain = path.join(root, "video"), path.join(root, "music"), path.join(root, "plain")
	os.mkdir(video)
	os.mkdir(music)
	os.mkdir(plain)
	io.writefile(path.join(video, "en.srt"), "1\n00:00:01,000 --> 00:00:20,000\nHello from English subs\n")
	io.writefile(path.join(video, "fr.srt"), "1\n00:00:01,000 --> 00:00:20,000\nBonjour sous-titres\n")
	ffmpeg({ "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30:duration=40", "-f", "lavfi", "-i", "sine=frequency=440:duration=40",
		"-i", path.join(video, "en.srt"), "-i", path.join(video, "fr.srt"), "-map", "0", "-map", "1", "-map", "2", "-map", "3",
		"-c:v", "libx264", "-pix_fmt", "yuv420p", "-g", "30", "-c:a", "aac", "-c:s", "srt",
		"-metadata:s:s:0", "language=eng", "-metadata:s:s:0", "title=English", "-metadata:s:s:1", "language=fra", path.join(video, "ep1.mkv") })
	ffmpeg({ "-f", "lavfi", "-i", "testsrc=size=1920x1080:rate=24:duration=20", "-f", "lavfi", "-i", "sine=frequency=330:duration=20",
		"-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", path.join(video, "ep2.mp4") })
	ffmpeg({ "-f", "lavfi", "-i", "sine=frequency=520:duration=60", "-metadata", "title=Plain Song", "-c:a", "libmp3lame", path.join(plain, "song.mp3") })
	local cover = path.join(root, "cover.png")
	ffmpeg({ "-f", "lavfi", "-i", "mandelbrot=size=600x600:rate=1", "-frames:v", "1", cover })
	ffmpeg({ "-f", "lavfi", "-i", "sine=frequency=260:duration=90", "-i", cover, "-map", "0", "-map", "1", "-c:a", "libmp3lame", "-c:v", "mjpeg",
		"-disposition:v", "attached_pic", "-metadata", "title=Cover Song", path.join(music, "cover_song.mp3") })
	os.mkdir(path.join(root, "images"))
	os.mv(cover, path.join(root, "images", "still.png"))
	io.writefile(stamp, "")
	return root
end

function uitest()
	exe()
	local root, build = dirs()
	local shots = path.join(build, "shots")
	os.tryrm(shots)
	os.mkdir(shots)
	local envs = { MEDIA = media(), SHOTS = shots }
	local failed = {}
	for _, script in ipairs(os.files(path.join(root, "tests", "ui", "*.txt"))) do
		local name = path.basename(script)
		print("ui " .. name)
		local ok = try { function () os.execv(binary(), { "--drive", script }, { envs = envs }); return true end }
		if not ok then table.insert(failed, name) end
	end
	print("shots in " .. shots)
	if #failed > 0 then raise("ui scenarios failed: " .. table.concat(failed, " ")) end
end
