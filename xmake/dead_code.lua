-- Zig declarations that no other occurrence references, as a candidate list.
-- Names are matched textually, so comments, strings and same-name methods count as uses.

local function scan(files)
	local words, declared, decls = {}, {}, {}
	for _, entry in ipairs(files) do
		local body = entry.body
		local number = 0
		for line in (body .. "\n"):gmatch("([^\n]*)\n") do
			number = number + 1
			local prefix, name = line:match("^(%s*[%w_%s]-)%s*fn%s+([%a_][%w_]*)%s*[=:(]")
			if not name then
				prefix, name = line:match("^(%s*[%w_%s]-)%s*const%s+([%a_][%w_]*)%s*[=:]")
			end
			if not name then
				prefix, name = line:match("^(%s*[%w_%s]-)%s*var%s+([%a_][%w_]*)%s*[=:]")
			end
			if name and not prefix:find("export", 1, true) then
				declared[name] = (declared[name] or 0) + 1
				decls[#decls + 1] = { name = name, file = entry.file, line = number }
			end
		end
		for word in body:gmatch("[%a_][%w_]*") do
			words[word] = (words[word] or 0) + 1
		end
	end
	local unused = {}
	for _, decl in ipairs(decls) do
		if decl.name ~= "main" and words[decl.name] == declared[decl.name] then
			unused[#unused + 1] = decl
		end
	end
	return unused
end

local function self_check()
	local unused = scan({
		{ file = "a.zig", body = "pub fn used() void {}\npub fn dead() void {}\nfn caller() void { used(); }\npub fn main() void { caller(); }\n" },
	})
	assert(#unused == 1 and unused[1].name == "dead", "dead code scan self-check failed")
end

function run(root, dir, strict)
	self_check()
	local files = {}
	for _, file in ipairs(os.files(path.join(dir, "src", "**.zig"))) do
		files[#files + 1] = { file = file, body = io.readfile(file) or "" }
	end
	local unused = scan(files)
	for _, decl in ipairs(unused) do
		print(string.format("%s:%d: %s", path.relative(decl.file, root), decl.line, decl.name))
	end
	if #unused > 0 then
		print(string.format("%d unused declaration%s", #unused, #unused == 1 and "" or "s"))
		if strict then
			raise("unused declarations found")
		end
	else
		print("dead code clean")
	end
end
