fn turned(at: vec2<f32>, angle: f32, low: vec2<f32>, high: vec2<f32>) -> f32 {
    let own = vec2<f32>(at.x * cos(angle) + at.y * sin(angle), at.y * cos(angle) - at.x * sin(angle));
    let part = clamp(min(own - low, high - own) * u_rune.scale + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
    return part.x * part.y;
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let ink = u_rune.params[0];
    let track = u_rune.params[1];
    let ring = u_rune.params[2];
    let needle = u_rune.params[3];
    let share = u_rune.params[4].x;
    let on = ring.w > 0.5;
    let first = radians(225.0);
    let span = radians(270.0);
    let at = (in.uv - 0.5) * u_rune.size;
    let far = u_rune.size.x * 0.5 - ring.y * 0.5 - 3.0;
    let wide = far * span / ring.x - ring.z;
    var c = vec4<f32>(0.0);
    for (var i = 0.0; i < ring.x; i += 1.0) {
        let part = i / max(ring.x - 1.0, 1.0);
        let seen = turned(at, first + span * part, vec2<f32>(-wide * 0.5, -far - ring.y * 0.5), vec2<f32>(wide * 0.5, -far + ring.y * 0.5));
        let tone = select(track, ink, on && part <= share);
        c = mix(c, vec4<f32>(tone.rgb, 1.0), seen);
    }
    let hand = turned(at, first + span * share, vec2<f32>(-needle.z * 0.5, -needle.x - needle.y), vec2<f32>(needle.z * 0.5, -needle.x));
    c = mix(c, vec4<f32>(select(track, ink, on).rgb, 1.0), hand);
    if c.a <= 0.0 { return vec4<f32>(0.0); }
    return rune_from_srgb(vec4<f32>(c.rgb / c.a, c.a));
}
