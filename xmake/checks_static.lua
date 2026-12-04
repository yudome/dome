function run(root, dir)
	local qml_files = table.join(os.files(path.join(root, "shell", "**", "*.qml")), os.files(path.join(root, "shell", "lockscreen", "*.qml")))
	local failures = {}
	local function relative(file)
		return path.relative(file, root)
	end
	local function each_line(file, visit)
		local body = io.readfile(file) or ""
		local number = 0
		for line in (body .. "\n"):gmatch("([^\n]*)\n") do
			number = number + 1
			visit(line, number)
		end
	end
	-- colors come from Config.qml
	local config = path.join(root, "shell", "services", "Config.qml")
	local color_keys = { color = true, barColor = true, textColor = true, fillColor = true }
	for _, file in ipairs(qml_files) do
		if file ~= config and not file:find("/cache/", 1, true) then
			each_line(file, function (line, number)
				local key, value = line:match("([%a_][%w_]*)%s*:%s*\"([^\"]*)\"")
				if key and color_keys[key] then
					local hex = value:match("^#(%x+)$")
					if (hex and #hex >= 3 and #hex <= 8) or value == "white" or value == "black" or value == "gray" or value == "grey" then
						failures[#failures + 1] = string.format("%s:%d: %s", relative(file), number, line)
					end
				end
			end)
		end
	end
	-- kit layers
	local kits = { ui = true, appkit = true, surfacekit = true }
	local scroll_owners = { ui = true, appkit = true }
	local retired = { "GlyphBar", "GlyphRow", "BarIcon", "RevealIcon", "AppIcon", "ArrowPill" }
	local data_visuals = { ["AgentFace.qml"] = true, ["Bubbles.qml"] = true, ["Stage.qml"] = true, ["Session.qml"] = true }
	local hint_words = { "to type", "to try", "to refresh", "to fetch", "to copy", "to build", "press", "click", "tap", "hit enter" }
	local modifiers = { "Alt", "Ctrl", "Super", "Shift" }
	local tokens = {}
	for line in (io.readfile(config) or ""):gmatch("[^\n]+") do
		local name = line:match("^%s*property%s+[%w_%.]+%s+([%w_]+)") or line:match("^%s*readonly%s+property%s+[%w_%.]+%s+([%w_]+)") or line:match("^%s*function%s+([%w_]+)")
		if name then
			tokens[name] = true
		end
	end
	local function block_set(lines, name)
		local found = {}
		local index = 0
		while index < #lines do
			local opened = lines[index + 1]:match("^(%s*)" .. name .. " {$") or lines[index + 1]:match("^(%s*)%w+: " .. name .. " {$")
			if opened then
				local last = index + 1
				while last < #lines and lines[last + 1] ~= opened .. "}" do
					last = last + 1
				end
				for current = index, last do
					found[current] = true
				end
				index = last + 1
			else
				index = index + 1
			end
		end
		return found
	end
	local function text_blocks(lines, name)
		local found = {}
		local index = 0
		while index < #lines do
			local opened = lines[index + 1]:match("^(%s*)" .. name .. " {$") or lines[index + 1]:match("^(%s*)delegate: " .. name .. " {$")
			if opened then
				local inner = opened .. "\t"
				local last = index + 1
				while last < #lines and lines[last + 1] ~= opened .. "}" do
					last = last + 1
				end
				local direct = {}
				for current = index + 1, last - 1 do
					local prop = lines[current + 1]
					if prop:sub(1, #inner) == inner and prop:sub(1, #inner + 1) ~= inner .. "\t" then
						direct[#direct + 1] = prop:gsub("^%s+", ""):gsub("%s+$", "")
					end
				end
				found[#found + 1] = { number = index + 1, direct = direct }
				index = last + 1
			else
				index = index + 1
			end
		end
		return found
	end
	local function hint_text(code)
		local lower = code:lower()
		for _, word in ipairs(hint_words) do
			if lower:match('"[^"]*%f[%w]' .. word .. '%f[%W][^"]*"') then
				return true
			end
		end
		for _, modifier in ipairs(modifiers) do
			if code:match('"' .. modifier .. '%s*"%s*%+') then
				return true
			end
		end
		return false
	end
	local function glyph_text(prop)
		if prop:match("^text:%s*Config%.icon%w+") or prop:match("^text:%s*Config%.glyph%(") then
			return true
		end
		local name = prop:match("^text:%s*Config%.(%w+)")
		return name ~= nil and name:match("^%w+Icon%w*$") ~= nil
	end
	local system_types = { "FileView", "Process", "Socket", "DataStream" }
	local system_owners = {
		["shell/services/Yudae.qml"] = true,
		["shell/services/Config.qml"] = true,
		["shell/services/Paths.qml"] = true,
		lockscreen = true,
	}
	for _, file in ipairs(qml_files) do
		if not file:find("/cache/", 1, true) then
			local body = io.readfile(file) or ""
			local lines = {}
			for line in (body .. "\n"):gmatch("([^\n]*)\n") do
				lines[#lines + 1] = line
			end
			table.remove(lines)
			local hints = block_set(lines, "Hint")
			local where = path.relative(file, dir):match("^([^/]+)/") or ""
			local rel = relative(file)
			local function fail(number, message)
				failures[#failures + 1] = string.format("%s:%d: %s", rel, number, message)
			end
			for index, line in ipairs(lines) do
				local code = line:gsub("//.*$", "")
				if code:match("%f[%w]Scrollbar%s*{") and not scroll_owners[where] then
					fail(index, "Scrollbar outside ui and appkit; use AppScroll")
				end
				if code:find("Behavior on contentY", 1, true) then
					fail(index, "Behavior on contentY; scrolling is never smoothed")
				end
				for _, name in ipairs(retired) do
					if code:match("%f[%w]" .. name .. "%s*{") then
						fail(index, name .. " is retired")
					end
				end
				if file ~= config and code:match("%f[%w]font%.pixelSize%s*:%s*%d") then
					fail(index, "font size literal; use a Config token or a Label role")
				end
				if file ~= config and code:match("%f[%w](radius|duration)%s*:%s*[1-9]") then
					fail(index, "radius or duration literal; use a Config token")
				end
				for name in code:gmatch("Config%.([%w_]+)") do
					if not tokens[name] then
						fail(index, "Config." .. name .. " does not exist")
					end
				end
				if file ~= config and path.filename(file) ~= "Hint.qml" and not hints[index - 1] and hint_text(code) then
					fail(index, "hint text outside Hint; draw hints through ui/Hint.qml")
				end
				if line:find("·", 1, true) then
					fail(index, "dot separator; separate with spacing")
				end
				if not system_owners[rel] and not system_owners[where] then
					for _, name in ipairs(system_types) do
						if code:match("%f[%w]" .. name .. "%s*{") or code:match("property%s+" .. name .. "%s") then
							fail(index, name .. " reads or runs the system; that belongs in yudaemond")
						end
					end
					if code:find("execDetached", 1, true) or code:find("XMLHttpRequest", 1, true) then
						fail(index, "QML runs or fetches; that belongs in yudaemond")
					end
				end
				if kits[where] and code:match("%f[%w]Yudae%f[%W]") then
					fail(index, where .. " talks to the daemon; move it into a feature Store")
				end
				if kits[where] and (code:match("import%s+qs%.features") or code:match('import%s+"%.%./features') or code:match('import%s+"%.%./%.%./features')) then
					fail(index, where .. " imports a feature")
				end
				if where == "ui" then
					local kit = code:match("import%s+qs%.(%w+)")
					if kit == "appkit" or kit == "surfacekit" then
						fail(index, "ui imports a kit")
					end
				end
			end
			if not kits[where] and not data_visuals[path.filename(file)] then
				for _, block in ipairs(text_blocks(lines, "Text")) do
					for _, prop in ipairs(block.direct) do
						if prop:match("^font%.pixelSize:%s*(Settings%.fontSize|Config%.fontSize)%s*$") or prop:sub(1, 11) == "font.family" then
							fail(block.number, "raw Text; use Label")
						end
						if glyph_text(prop) then
							fail(block.number, "glyph drawn as Text; use Icon")
						end
					end
				end
				for _, block in ipairs(text_blocks(lines, "Label")) do
					for _, prop in ipairs(block.direct) do
						if glyph_text(prop) then
							fail(block.number, "glyph drawn as Label; use Icon or IconButton")
						end
					end
				end
			end
			for _, block in ipairs(text_blocks(lines, "Image")) do
				local bounded = false
				for _, prop in ipairs(block.direct) do
					if prop:match("^sourceSize") or prop:find("image://", 1, true) or prop:find("root.tile(", 1, true) then
						bounded = true
					end
				end
				if not bounded then
					fail(block.number, "Image without sourceSize decodes at full size; set sourceSize or stream it as image://tile")
				end
			end
		end
	end
	local qmldir = path.join(root, "shell", "ui", "qmldir")
	local qmldir_body = io.readfile(qmldir) or ""
	for _, name in ipairs(retired) do
		if qmldir_body:match("^" .. name .. " ") then
			failures[#failures + 1] = relative(qmldir) .. ": " .. name .. " is retired"
		end
	end
	if #failures > 0 then
		for _, failure in ipairs(failures) do
			print(failure)
		end
		print(string.format("shell rules broken: %d", #failures))
		return false
	end
	print("colors and kit layers hold")
	return true
end
