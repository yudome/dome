local function size_kib(dir)
	if not os.isdir(dir) then return 0 end
	return tonumber(os.iorunv("du", { "-sk", "--", dir }):match("^%d+"))
end

function run(workspace, name, packages)
	local build = path.join(os.projectdir(), "build")
	local cache = path.join(build, "cargo-cache", name)
	local out = path.join(build, "rust", name)
	local cap = tonumber(os.getenv("YUDA_RUST_CACHE_MB") or "4096")
	assert(cap and cap >= 0, "YUDA_RUST_CACHE_MB must be nonnegative")
	local args = { "build" }
	if os.isfile(path.join(workspace, "Cargo.lock")) then table.insert(args, "--locked") end
	for _, pkg in ipairs(packages) do
		table.insert(args, "-p")
		table.insert(args, pkg)
	end
	if #packages == 0 then table.insert(args, "--workspace") end
	local env = os.getenvs()
	env.CARGO_TARGET_DIR = out
	env.CARGO_BUILD_BUILD_DIR = cache
	env.CARGO_INCREMENTAL = env.CARGO_INCREMENTAL or "1"
	env.CARGO_PROFILE_DEV_DEBUG = env.CARGO_PROFILE_DEV_DEBUG or "1"
	os.execv("cargo", args, { curdir = workspace, envs = env })
	if cap == 0 or size_kib(cache) <= cap * 1024 then return end
	os.rm(path.join(cache, "debug", "incremental"))
	if size_kib(cache) > cap * 1024 then
		os.rm(cache)
	end
	print("trimmed " .. name .. " Cargo intermediates to fit YUDA_RUST_CACHE_MB")
end
