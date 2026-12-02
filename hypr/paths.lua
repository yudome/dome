local repo = require("repo")

local rel = "cache/.shell"
local file = io.open(repo .. "/shell/config/paths.toml", "r")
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

return {
	cache = repo .. "/" .. rel,
}
