local programs = require("session.programs")

return {
    -- { "foot", "foot --server" },
    { "ghostty", "sh -c 'systemctl --user import-environment WAYLAND_DISPLAY HYPRLAND_INSTANCE_SIGNATURE && systemctl --user start app-com.mitchellh.ghostty.service'" },
    { "quickshell", programs.quickshell },
    { "polkit-gnome-au", "/usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1" },
}
