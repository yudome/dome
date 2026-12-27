import("core.base.option")

local lsregister = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"

local function link(target, at)
	os.mkdir(path.directory(at))
	os.tryrm(at)
	os.ln(target, at)
end

local function macos(root, binary, custom)
	local home = os.getenv("HOME")
	local app = path.join(custom or path.join(home, "Applications"), "Oculus.app")
	local contents = path.join(app, "Contents")
	os.tryrm(app)
	os.mkdir(path.join(contents, "MacOS"))
	os.mkdir(path.join(contents, "Resources"))
	os.cp(path.join(root, "assets", "Info.plist"), path.join(contents, "Info.plist"))
	os.cp(path.join(root, "assets", "OFL-GoogleSansCode.txt"), path.join(contents, "Resources"))
	local exe = path.join(contents, "MacOS", "oculus")
	os.cp(binary, exe)
	os.execv("chmod", { "0755", exe })
	os.execv("codesign", { "--force", "--sign", "-", app }, { try = true })
	local bin = custom and path.join(custom, "bin", "oculus") or path.join(home, ".local", "bin", "oculus")
	link(exe, bin)
	if not custom and os.isfile(lsregister) then os.execv(lsregister, { "-f", app }, { try = true }) end
	print("installed " .. app)
	print("linked " .. bin)
end

local function linux(root, binary, custom)
	local prefix = custom or os.getenv("PREFIX") or path.join(os.getenv("HOME"), ".local")
	local bin = path.join(prefix, "bin", "oculus")
	local apps = path.join(prefix, "share", "applications")
	os.mkdir(path.directory(bin))
	os.mkdir(apps)
	os.execv("install", { "-m", "0755", binary, bin })
	os.cp(path.join(root, "assets", "oculus.desktop"), path.join(apps, "oculus.desktop"))
	os.execv("update-desktop-database", { apps }, { try = true })
	print("installed " .. bin)
	print("installed " .. path.join(apps, "oculus.desktop"))
end

function main(binary)
	local root = os.projectdir()
	local custom = option.get("installdir")
	if os.host() == "macosx" then macos(root, binary, custom) else linux(root, binary, custom) end
end
