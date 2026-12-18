local dir = os.scriptdir()

local function build()
	os.execv("cargo", { "build", "--release", "--manifest-path", path.join(dir, "Cargo.toml"), "-p", "lupa-cli", "-p", "lupa-engine" }, { curdir = dir })
end

local function shquote(value)
	return "'" .. value:gsub("'", "'\\''") .. "'"
end

target("lupa")
	set_kind("phony")
	set_default(true)
	set_installdir(yudae_prefix())
	on_build(build)
	before_install(function ()
		build()
	end)
	after_install(function (target_)
		local bin = path.join(dir, "target", "release")
		local bindir = target_:installdir("bin")
		local libdir = path.join(target_:installdir(), "lib", "lupa")
		os.execv("mkdir", { "-p", bindir, libdir })

		for _, name in ipairs({ "lupa", "lupa-engine", "lupa-engine-worker" }) do
			local tmp = path.join(bindir, name .. ".new")
			os.execv("install", { "-m", "0755", path.join(bin, name), tmp })
			os.mv(tmp, path.join(bindir, name), { force = true })
		end

		local root = os.getenv("LUPA_LLAMA_MTMD_DIR")
		if not root or root == "" then
			local data = os.getenv("LUPA_DATA")
			if not data or data == "" then
				data = path.join(os.getenv("HOME") or "", "lupa-data")
			end
			root = path.join(data, "runtime", "llama-mtmd")
		end
		local llama = path.join(root, "build", "bin")
		if os.isdir(llama) then
			os.execv("/bin/sh", { "-c", "cp -a " .. shquote(llama) .. "/lib*.so* " .. shquote(libdir) .. "/" })
		end
		local sherpa = path.join(dir, "target", "sherpa-onnx-prebuilt", "sherpa-onnx-v2.0.4-linux-x64-shared-lib", "lib")
		if os.isdir(sherpa) then
			os.execv("/bin/sh", { "-c", "cp -a " .. shquote(sherpa) .. "/*.so* " .. shquote(libdir) .. "/" })
		end
		local providers = {
			"libonnxruntime_providers_shared.so",
			"libonnxruntime_providers_cuda.so",
			"libonnxruntime_providers_tensorrt.so",
		}
		for _, name in ipairs(providers) do
			local src = path.join(bin, name)
			if os.isfile(src) then
				local dst = path.join(libdir, name)
				os.execv("cp", { "-Lf", src, dst })
				os.execv("ln", { "-sfn", dst, path.join(bindir, name) })
			end
		end

		for _, name in ipairs({ "lupa", "lupa-engine", "lupa-engine-worker" }) do
			os.execv("patchelf", { "--set-rpath", "$ORIGIN/../lib/lupa", path.join(bindir, name) })
		end
		os.execv("/bin/sh", { "-c", "for f in " .. shquote(libdir) .. "/*.so*; do patchelf --set-rpath '$ORIGIN' \"$f\"; done" })
		print("installed lupa, lupa-engine, lupa-engine-worker into " .. bindir)
		print("installed lupa libraries into " .. libdir)
	end)

target("lupa-tests")
	set_kind("phony")
	set_default(false)
	add_tests("rust")
	on_test(function ()
		return os.execv("cargo", { "test", "--release", "--workspace", "--manifest-path", path.join(dir, "Cargo.toml") }, { try = true, curdir = dir }) == 0
	end)
