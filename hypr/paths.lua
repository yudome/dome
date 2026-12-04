local repo = require("repo")

local pipe = io.popen("bash '" .. repo .. "/vm/paths.sh' '" .. repo .. "'")
local cache = pipe and pipe:read("*l") or nil
if pipe then pipe:close() end

return {
	cache = cache or (repo .. "/cache/.shell"),
}
