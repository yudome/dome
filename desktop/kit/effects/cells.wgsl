fn stored(tex: texture_2d<f32>, slot: RuneShaderTex, at: vec2<i32>) -> vec4<f32> {
    let c = textureLoad(tex, vec2<i32>(slot.atlas_uv.xy) + at, 0);
    return vec4<f32>(rune_linear_to_srgb(c.rgb), c.a);
}

fn letter(place: i32, inside: vec2<f32>) -> f32 {
    let sheet = u_rune.params[0];
    let each = u_rune.tex[1].atlas_uv.zw / sheet.xy;
    let corner = vec2<f32>(f32(place % i32(sheet.x)), f32(place / i32(sheet.x))) * each;
    let at = inside * each - vec2<f32>(0.5);
    let low = floor(at);
    let part = at - low;
    let last = each - vec2<f32>(1.0);
    let a = vec2<i32>(corner + clamp(low, vec2<f32>(0.0), last));
    let b = vec2<i32>(corner + clamp(low + vec2<f32>(1.0), vec2<f32>(0.0), last));
    let slot = u_rune.tex[1];
    let upper = mix(stored(t_tex1, slot, a).a, stored(t_tex1, slot, vec2<i32>(b.x, a.y)).a, part.x);
    let lower = mix(stored(t_tex1, slot, vec2<i32>(a.x, b.y)).a, stored(t_tex1, slot, b).a, part.x);
    return mix(upper, lower, part.y);
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let slot = u_rune.tex[0];
    if (slot.atlas_uv.z <= 0.0) { return vec4<f32>(0.0); }
    let count = vec2<f32>(slot.size.x, (slot.size.y - 1.0) / 3.0);
    let rows = i32(count.y);
    let own = count * u_rune.params[0].zw;
    let grown = min(u_rune.size.x / own.x, u_rune.size.y / own.y) * own;
    let at = (in.uv * u_rune.size - (u_rune.size - grown) * 0.5) / grown * count;
    if (at.x < 0.0 || at.y < 0.0 || at.x >= count.x || at.y >= count.y) {
        return rune_from_srgb(vec4<f32>(stored(t_tex0, slot, vec2<i32>(0, rows * 3)).rgb, 1.0));
    }
    let cell = vec2<i32>(at);
    let ink = stored(t_tex0, slot, cell).rgb;
    let back = stored(t_tex0, slot, cell + vec2<i32>(0, rows)).rgb;
    let which = round(stored(t_tex0, slot, cell + vec2<i32>(0, rows * 2)).rgb * 255.0);
    var cover = 0.0;
    if (which.b > 127.0) { cover = letter(i32(which.r + which.g * 256.0), fract(at)); }
    return rune_from_srgb(vec4<f32>(mix(back, ink, cover), 1.0));
}
