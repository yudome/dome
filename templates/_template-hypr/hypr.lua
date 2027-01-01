local options = DOME_PLUGIN.options

hl.config({
    plugin = {
        template_hypr = {
            enabled = options.enabled ~= false,
        },
    },
})
