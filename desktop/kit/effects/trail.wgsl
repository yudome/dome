fn spot(i: i32) -> vec2<f32> {
    let pair = u_rune.params[3 + i / 2];
    return select(pair.xy, pair.zw, i % 2 == 1);
}

fn away(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let along = b - a;
    let share = clamp(dot(p - a, along) / max(dot(along, along), 0.0001), 0.0, 1.0);
    return distance(p, a + along * share);
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let count = i32(u_rune.params[2].x);
    if count < 2 { return vec4<f32>(0.0); }
    let at = in.uv * u_rune.size;
    var near = 100000.0;
    for (var i = 1; i < count; i++) { near = min(near, away(at, spot(i - 1), spot(i))); }
    let cover = clamp(0.5 - (near - 0.5 * u_rune.params[1].x) * u_rune.scale, 0.0, 1.0);
    let ink = u_rune.params[0];
    return rune_from_srgb(vec4<f32>(ink.rgb, ink.a * cover));
}
