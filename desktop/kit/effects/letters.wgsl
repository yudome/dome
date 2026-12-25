fn stored(at: vec2<i32>) -> vec3<f32> {
    return rune_linear_to_srgb(textureLoad(t_tex1, vec2<i32>(u_rune.tex[1].atlas_uv.xy) + at, 0).rgb);
}

fn cover(place: i32, inside: vec2<f32>, tall: f32) -> f32 {
    let sheet = u_rune.params[0];
    let slot = u_rune.tex[0].atlas_uv;
    let each = slot.zw / sheet.xy;
    let corner = slot.xy + vec2<f32>(f32(place % i32(sheet.x)), f32(place / i32(sheet.x))) * each;
    let wide = max(each.y / (tall * u_rune.scale), 1.0);
    let steps = i32(min(ceil(wide), 8.0));
    let last = each - vec2<f32>(1.0);
    var sum = 0.0;
    for (var y = 0; y < steps; y++) {
        for (var x = 0; x < steps; x++) {
            let away = (vec2<f32>(f32(x), f32(y)) + vec2<f32>(0.5)) / f32(steps) - vec2<f32>(0.5);
            let at = clamp(inside * each - vec2<f32>(0.5) + away * wide, vec2<f32>(0.0), last);
            let low = floor(at);
            let part = at - low;
            let a = vec2<i32>(corner + low);
            let b = vec2<i32>(corner + min(low + vec2<f32>(1.0), last));
            let upper = mix(textureLoad(t_tex0, a, 0).a, textureLoad(t_tex0, vec2<i32>(b.x, a.y), 0).a, part.x);
            let lower = mix(textureLoad(t_tex0, vec2<i32>(a.x, b.y), 0).a, textureLoad(t_tex0, b, 0).a, part.x);
            sum += mix(upper, lower, part.y);
        }
    }
    return sum / f32(steps * steps);
}

fn picture(uv: vec2<f32>) -> vec4<f32> {
    let sheet = u_rune.params[0];
    let ramp = u_rune.params[1];
    let tall = u_rune.size.y / ramp.x;
    let cell = vec2<f32>(tall * sheet.z / sheet.w, tall);
    let at = uv * u_rune.size / cell;
    let middle = (floor(at) + vec2<f32>(0.5)) * cell / u_rune.size;
    let reach = cell * 0.25 / u_rune.size;
    var c = rune_sample_srgb(middle) * 0.2;
    for (var i = 0; i < 4; i++) {
        let way = vec2<f32>(f32(i % 2) * 2.0 - 1.0, f32(i / 2) * 2.0 - 1.0);
        c += rune_sample_srgb(min(middle + way * reach, vec2<f32>(1.0))) * 0.2;
    }
    let light = max(max(c.r, c.g), c.b);
    let place = i32(clamp(light, 0.0, 1.0) * (ramp.y - 1.0) + 0.5);
    return vec4<f32>(c.rgb / max(light, 0.004) * cover(place, fract(at), tall), 1.0);
}

fn program(uv: vec2<f32>) -> vec4<f32> {
    let slot = u_rune.tex[1];
    if (slot.atlas_uv.z <= 0.0) { return vec4<f32>(0.0); }
    let count = vec2<f32>(slot.size.x, (slot.size.y - 1.0) / 3.0);
    let rows = i32(count.y);
    let own = count * u_rune.params[0].zw;
    let grown = min(u_rune.size.x / own.x, u_rune.size.y / own.y) * own;
    let at = (uv * u_rune.size - (u_rune.size - grown) * 0.5) / grown * count;
    if (at.x < 0.0 || at.y < 0.0 || at.x >= count.x || at.y >= count.y) { return vec4<f32>(stored(vec2<i32>(0, rows * 3)), 1.0); }
    let cell = vec2<i32>(at);
    let back = stored(cell + vec2<i32>(0, rows));
    let which = round(stored(cell + vec2<i32>(0, rows * 2)) * 255.0);
    if (which.b < 128.0) { return vec4<f32>(back, 1.0); }
    let ink = stored(cell);
    return vec4<f32>(mix(back, ink, cover(i32(which.r + which.g * 256.0), fract(at), grown.y / count.y)), 1.0);
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    if (u_rune.params[1].x > 0.0) { return rune_from_srgb(picture(in.uv)); }
    return rune_from_srgb(program(in.uv));
}
