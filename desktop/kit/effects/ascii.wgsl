@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let sheet = u_rune.params[0];
    let ramp = u_rune.params[1];
    let tall = u_rune.size.y / ramp.x;
    let cell = vec2<f32>(tall * sheet.z / sheet.w, tall);
    let at = in.uv * u_rune.size / cell;
    let middle = (floor(at) + vec2<f32>(0.5)) * cell / u_rune.size;
    let reach = cell * 0.25 / u_rune.size;
    var c = rune_sample_srgb(middle) * 0.2;
    for (var i = 0; i < 4; i++) {
        let way = vec2<f32>(f32(i % 2) * 2.0 - 1.0, f32(i / 2) * 2.0 - 1.0);
        c += rune_sample_srgb(min(middle + way * reach, vec2<f32>(1.0))) * 0.2;
    }
    let light = max(max(c.r, c.g), c.b);
    let ink = c.rgb / max(light, 0.004);
    let place = i32(clamp(light, 0.0, 1.0) * (ramp.y - 1.0) + 0.5);
    let slot = u_rune.tex[0];
    let each = slot.atlas_uv.zw / sheet.xy;
    let corner = vec2<f32>(f32(place % i32(sheet.x)), f32(place / i32(sheet.x))) * each;
    let inside = clamp(fract(at) * each, vec2<f32>(0.5), each - vec2<f32>(0.5)) - vec2<f32>(0.5);
    let low = floor(inside);
    let part = inside - low;
    let a = vec2<i32>(slot.atlas_uv.xy + corner + low);
    let b = vec2<i32>(slot.atlas_uv.xy + corner + min(low + vec2<f32>(1.0), each - vec2<f32>(1.0)));
    let upper = mix(textureLoad(t_tex0, a, 0).a, textureLoad(t_tex0, vec2<i32>(b.x, a.y), 0).a, part.x);
    let lower = mix(textureLoad(t_tex0, vec2<i32>(a.x, b.y), 0).a, textureLoad(t_tex0, b, 0).a, part.x);
    return rune_from_srgb(vec4<f32>(ink * mix(upper, lower, part.y), 1.0));
}
