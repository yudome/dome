local find = {}

function find.file(paths)
  for _, path in ipairs(paths) do
    local file = io.open(path)
    if file then
      file:close()
      return path
    end
  end
end

function find.program(name, others)
  local paths = {}
  for dir in (os.getenv("PATH") or ""):gmatch("[^:]+") do paths[#paths + 1] = dir .. "/" .. name end
  for _, path in ipairs(others or {}) do paths[#paths + 1] = path end
  return find.file(paths)
end

return find
