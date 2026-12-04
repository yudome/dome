local util = import("util")
local trim = util.trim
local capture = util.capture
function vm(dir, root)
	local function run_images(args)
		os.execv(path.join(dir, "images"), args, { curdir = root })
	end
	import("core.base.option")
	local args = table.wrap(option.get("args") or {})
	if #args == 0 then
		print("usage: xmake vm images|conduit|ensure|overlay|snapshot|restore|backup|list|bench [tag] (running VMs: yudae vm)")
		raise("missing vm verb")
	end
	if args[1] == "conduit" then
		os.execv(path.join(dir, "conduit"), {}, { curdir = root })
		return
	end
	if option.get("force") then
		args[#args + 1] = "--force"
	end
	if option.get("snapshot") then
		args[#args + 1] = "--snapshot"
		args[#args + 1] = tostring(option.get("snapshot"))
	end
	run_images(args)
end
function doctor(dir, root)
	import("core.base.option")
	local json = option.get("json") and true or false
	local missing = 0
	if not json then
		local function mark(ok, label)
			print((ok and "ok   " or "miss ") .. label)
			if not ok then missing = 1 end
		end
		for _, tool in ipairs({ "zig", "xmake", "make", "qemu-system-x86_64", "qemu-img", "mkosi", "pasta", "nft", "unshare" }) do
			mark(capture("command -v " .. tool) ~= "", tool)
		end
		for _, path_ in ipairs({ "/usr/lib/virtiofsd", "/usr/bin/passt", "/dev/kvm", "/dev/vhost-vsock", "/dev/dri/renderD128" }) do
			mark(os.exists(path_), path_)
		end
		mark(os.isfile(path.join(root, "build", "bin", "yudaemond")), "daemon binary")
		mark(os.isfile("/usr/include/ghostty/vt.h") and os.isfile("/usr/lib/libghostty-vt.so"), "libghostty-vt (terminal wallpapers)")
		mark(capture("command -v luajit") ~= "", "luajit (terminal wallpapers)")
		mark(os.execv("systemctl", { "--user", "is-enabled", "yudaemond" }, { try = true, stdout = "/dev/null", stderr = "/dev/null" }) == 0, "yudaemond.service")
		print("")
	end
	local daemon = path.join(root, "build", "bin", "yudaemond")
	if not os.isfile(daemon) then
		raise("build yudaemond first: it runs the NVIDIA checks")
	end
	os.execv(daemon, json and { "--json", "vm", "doctor" } or { "vm", "doctor" })
	if missing ~= 0 then
		raise("doctor found missing pieces")
	end
end
