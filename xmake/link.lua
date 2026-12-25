function run(root)
	local home = os.getenv("HOME")
	local failed = 0
	local function link_one(src, dst)
		if os.islink(dst) then
			if os.readlink(dst) == src then
				return
			end
			os.rm(dst)
		elseif os.exists(dst) then
			print("refused " .. dst .. ": a real file is there")
			failed = 1
			return
		end
		os.mkdir(path.directory(dst))
		os.ln(src, dst)
		print("linked " .. dst .. " -> " .. src)
	end
	local entries = os.files(path.join(root, "config", "*"))
	for _, dir in ipairs(os.dirs(path.join(root, "config", "*"))) do
		entries[#entries + 1] = dir
	end
	if os.exists(path.join(root, "config", ".claude")) then
		entries[#entries + 1] = path.join(root, "config", ".claude")
	end
	local mimeapps = path.join(root, "config", "hyprland-mimeapps.list")
	local old_mimeapps = path.join(home, ".config", "hyprland-mimeapps.list")
	if os.islink(old_mimeapps) and os.readlink(old_mimeapps) == mimeapps then
		os.rm(old_mimeapps)
	end
	for _, entry in ipairs(entries) do
		if entry ~= mimeapps then
			link_one(entry, path.join(home, ".config", path.filename(entry)))
		end
	end
	link_one(mimeapps, path.join(home, ".local", "share", "applications", "hyprland-mimeapps.list"))
	link_one(path.join(root, "hypr"), path.join(home, ".config", "hypr"))
	if os.isdir(path.join(root, ".git")) then
		os.execv("git", { "-C", root, "config", "core.hooksPath", ".githooks" })
	end
	for _, unit in ipairs({ "yudaemond.service", "yudae-plugins.service", "yudae-plugins.path", "agentd.service", "agentd.socket", "lupa-server.service" }) do
		link_one(path.join(root, "systemd", "user", unit), path.join(home, ".config", "systemd", "user", unit))
	end
	local files = {
		{ "config/applications/lupa.desktop", ".local/share/applications/lupa.desktop" },
		{ "app/icons/lupa.png", ".local/share/icons/hicolor/512x512/apps/lupa.png" },
		{ "systemd/user/org.kde.kded6.service", ".local/share/dbus-1/services/org.kde.kded6.service" },
		{ "desktop/shell/assets/providers/opencode.svg", ".local/share/icons/hicolor/scalable/apps/opencode.svg" },
		{ "desktop/shell/assets/providers/claude.svg", ".local/share/icons/hicolor/scalable/apps/claude.svg" },
		{ "desktop/shell/assets/providers/codex.svg", ".local/share/icons/hicolor/scalable/apps/codex.svg" },
		{ "desktop/shell/assets/providers/opencode-logo.png", ".local/share/icons/hicolor/256x256/apps/opencode.png" },
	}
	for _, file in ipairs(files) do
		link_one(path.join(root, file[1]), path.join(home, file[2]))
	end
	if failed ~= 0 then
		raise("link incomplete")
	end
end
