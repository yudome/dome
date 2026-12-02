function trim(text)
	return ((text or ""):gsub("^%s+", ""):gsub("%s+$", ""))
end
function capture(command)
	return trim(os.iorunv("sh", { "-c", command }))
end
function cache_dir()
	local repo = os.projectdir()
	local rel = "cache/.shell"
	local file = io.open(path.join(repo, "shell", "config", "paths.toml"), "r")
	if file then
		for line in file:lines() do
			local found = line:match('^%s*cacheDir%s*=%s*"([^"]+)"')
			if found then
				rel = found
				break
			end
		end
		file:close()
	end
	return path.join(repo, rel)
end
function cache_file(name)
	return path.join(cache_dir(), name)
end
function size_mb(at)
	local total = 0
	for _, file in ipairs(os.files(path.join(at, "**"))) do
		total = total + (os.filesize(file) or 0)
	end
	return math.floor(total / (1024 * 1024))
end
function escape(text)
	return (text:gsub("\\", "\\\\"):gsub('"', '\\"'))
end
