local home = os.getenv("HOME") or ""

hl.env("PATH", table.concat({
  os.getenv("YUDAE_BIN") or home .. "/.local/bin",
  home .. "/.local/bin",
  home .. "/.opencode/bin",
  home .. "/.bun/bin",
  home .. "/go/bin",
  os.getenv("PATH") or "/usr/bin",
}, ":"))

if io.open("/dev/nvidia0") then
  hl.env("LIBVA_DRIVER_NAME", "nvidia")
  hl.env("__GLX_VENDOR_LIBRARY_NAME", "nvidia")
  hl.env("GBM_BACKEND", "nvidia-drm")

  local vendors = io.popen and io.popen("cat /sys/class/drm/card*/device/vendor 2>/dev/null | sort -u")
  local only = vendors and vendors:read("*a") or ""
  if vendors then vendors:close() end
  local egl = "/usr/share/glvnd/egl_vendor.d/10_nvidia.json"
  if only == "0x10de\n" and not os.getenv("__EGL_VENDOR_LIBRARY_FILENAMES") and io.open(egl) then
    hl.env("__EGL_VENDOR_LIBRARY_FILENAMES", egl)
  end
end

hl.env("QT_QPA_PLATFORMTHEME", "kde")
hl.env("QML_DISABLE_DISTANCEFIELD", "1")
hl.env("BROWSER", "helium-browser")
