fn cover(at: vec2<f32>, low: vec2<f32>, high: vec2<f32>) -> f32 {
    let part = clamp(min(at - low, high - at) * u_rune.scale + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
    return part.x * part.y;
}

fn whole(v: vec2<f32>) -> vec2<f32> { return floor(v * u_rune.scale + 0.5) / u_rune.scale; }

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let ink = u_rune.params[0];
    let dim = u_rune.params[1];
    let well = u_rune.params[2];
    let box = u_rune.params[3];
    let look = u_rune.params[4];
    let stops = u_rune.params[5].x;
    let above = u_rune.params[5].y;
    let dot = u_rune.params[5].z;
    let grown = u_rune.params[7].x;
    let knob = box.y;
    let wide = u_rune.size.x;
    let middle = knob * 0.5 + u_rune.params[6].x * (wide - knob);
    let at = in.uv * u_rune.size - vec2<f32>(0.0, above);
    var c = vec4<f32>(0.0);
    c = mix(c, vec4<f32>(well.rgb, 1.0), cover(at, vec2<f32>(0.0), vec2<f32>(wide, box.x)));
    c = mix(c, vec4<f32>(ink.rgb, 1.0), look.x * cover(at, vec2<f32>(0.0), whole(vec2<f32>(middle, box.x))));
    for (var i = 0.0; i < stops; i += 1.0) {
        let x = knob * 0.5 + select(0.0, i / max(stops - 1.0, 1.0), stops > 1.0) * (wide - knob);
        let low = ceil(vec2<f32>(x - dot * 0.5, box.x + box.z) * u_rune.scale - 0.5) / u_rune.scale;
        let lit = select(look.x * 4.0, 1.0, x <= middle + 0.5) * cover(at, low, low + dot);
        c = c + vec4<f32>(ink.rgb * lit, lit) * (1.0 - c.a);
    }
    let half = vec2<f32>(knob * 0.5, box.x * 0.5 + box.w) * grown;
    let center = vec2<f32>(middle, box.x * 0.5);
    c = mix(c, vec4<f32>(ink.rgb, 1.0), cover(at, center - half, center + half));
    let line = vec2<f32>(look.y * 0.5, (box.x + 2.0 * box.w) * 0.2) * grown;
    c = mix(c, vec4<f32>(dim.rgb, 1.0), cover(at, center - line, center + line));
    if c.a <= 0.0 { return vec4<f32>(0.0); }
    return rune_from_srgb(vec4<f32>(c.rgb / c.a, c.a));
}
