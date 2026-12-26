local home = os.getenv("HOME") or ""

hl.env("PATH", table.concat({
  os.getenv("YUDAE_BIN") or home .. "/.local/bin",
  home .. "/.local/bin",
  home .. "/.opencode/bin",
  home .. "/.bun/bin",
  home .. "/go/bin",
  os.getenv("PATH") or "/usr/bin",
}, ":"))

local nvidia = io.open("/dev/nvidia0")

if nvidia then
  nvidia:close()
  hl.env("LIBVA_DRIVER_NAME", "nvidia")
  hl.env("__GLX_VENDOR_LIBRARY_NAME", "nvidia")
  hl.env("GBM_BACKEND", "nvidia-drm")

  local only, seen = true, false
  for card = 0, 9 do
    local file = io.open("/sys/class/drm/card" .. card .. "/device/vendor", "r")
    if file then
      if (file:read("*l") or "") ~= "0x10de" then only = false end
      file:close()
      seen = true
    end
  end

  local egl = "/usr/share/glvnd/egl_vendor.d/10_nvidia.json"
  if only and seen and not os.getenv("__EGL_VENDOR_LIBRARY_FILENAMES") then
    local libraries = io.open(egl)
    if libraries then
      libraries:close()
      hl.env("__EGL_VENDOR_LIBRARY_FILENAMES", egl)
    end
  end
end

hl.env("QT_QPA_PLATFORMTHEME", "kde")
hl.env("QML_DISABLE_DISTANCEFIELD", "1")
hl.env("BROWSER", require("session.programs").browser)
