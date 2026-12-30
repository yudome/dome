local suppressMaximizeRule = hl.window_rule({
    name  = "suppress-maximize-events",
    match = { class = ".*" },

    suppress_event = "maximize",
})

hl.layer_rule({
    name  = "static-shell-layers",
    match = { namespace = "^(tooltip|launcher|yudae-wallpaper-plugin)$" },

    no_anim = true,
})

hl.layer_rule({
    name  = "remote-sign-over-the-lock",
    match = { namespace = "^remote-(sign|cover)$" },

    above_lock = 2,
})

hl.window_rule({
    name  = "fix-xwayland-drags",
    match = {
        class      = "^$",
        title      = "^$",
        xwayland   = true,
        float      = true,
        fullscreen = false,
        pin        = false,
    },

    no_focus = true,
})

hl.window_rule({
    name  = "move-hyprland-run",
    match = { class = "hyprland-run" },

    move  = "20 monitor_h-120",
    float = true,
})


hl.window_rule({
    name  = "float-oculus",
    match = { class = "app.oculus" },

    float  = true,
    center = true,
})


hl.window_rule({
    name  = "no-shadow-on-tiled",
    match = { float = false },

    no_shadow = true,
})
