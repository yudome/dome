local home = os.getenv("HOME") or ""
local vendor = io.open("/sys/class/dmi/id/sys_vendor", "r")
local guest = vendor ~= nil and (vendor:read("*l") or ""):find("QEMU") ~= nil

if vendor then vendor:close() end

return {
	repo = os.getenv("DOTFILES_REPO") or (home .. "/dotfiles"),
	guest = guest,
	sandbox = os.getenv("YUDAE_SANDBOX") ~= nil,
	state = (os.getenv("XDG_STATE_HOME") or (home .. "/.local/state")) .. "/yudae",
}
