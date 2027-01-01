local options = YUDAE_PLUGIN.options or {}
local enabled = options.enabled ~= false

local shadow = {
    enabled = enabled,
    range = options.range,
    offset = options.offset,
    alpha = options.alpha,
    contact = options.contact,
}

hl.config({
    decoration = {
        shadow = {
            enabled = not enabled,
        },
    },
    plugin = {
        shadow = shadow,
    },
})
