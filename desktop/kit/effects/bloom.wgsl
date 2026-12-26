fn at(p: vec2<f32>) -> vec3<f32> { return rune_sample_srgb(p / u_rune.pixel_size).rgb; }

fn whole() -> vec2<f32> { return round(select(u_rune.pixel_size / vec2<f32>(0.75, 0.5), u_rune.pixel_size, u_rune.params[0].z > 3.5)); }
fn near_room() -> vec2<f32> { return max(floor(whole() * 0.5), vec2<f32>(1.0)); }
fn far_room() -> vec2<f32> { return max(floor(whole() * 0.25), vec2<f32>(1.0)); }
fn near(p: vec2<f32>) -> vec3<f32> { return at(clamp(p, vec2<f32>(0.5), near_room() - vec2<f32>(0.5))); }
fn far(p: vec2<f32>) -> vec3<f32> { return at(vec2<f32>(near_room().x, 0.0) + clamp(p, vec2<f32>(0.5), far_room() - vec2<f32>(0.5))); }

fn lit(p: vec2<f32>) -> vec3<f32> {
    let c = near(p);
    return c * smoothstep(u_rune.params[0].y, 1.0, dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)));
}

fn read(stage: i32, p: vec2<f32>, i: f32) -> vec3<f32> {
    switch stage {
        case 0: { return lit(p + vec2<f32>(i, 0.0)); }
        case 1: { return near(p + vec2<f32>(0.0, i)); }
        case 2: { return near(p * 2.0 + vec2<f32>(i * 2.0, 0.0)); }
        default: { return far(p + vec2<f32>(0.0, i)); }
    }
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let p = in.uv * u_rune.pixel_size;
    let stage = i32(u_rune.params[0].z);
    if (stage == 4) { return vec4<f32>(rune_from_srgb(vec4<f32>((near(p * 0.5) + far(p * 0.25)) * u_rune.params[0].x, 1.0)).rgb, 0.0); }
    let close = all(p < near_room());
    let own = p - vec2<f32>(near_room().x, 0.0);
    if (stage >= 2 && close) { return rune_sample(in.uv); }
    if (stage < 2 && !close) { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }
    if (stage >= 2 && (own.x < 0.0 || any(own >= far_room()))) { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }
    var share = array<f32, 5>(0.2270, 0.1946, 0.1216, 0.0541, 0.0162);
    let start = select(own, p, stage < 2);
    var sum = read(stage, start, 0.0) * share[0];
    for (var i = 1; i < 5; i++) { sum += (read(stage, start, f32(i)) + read(stage, start, -f32(i))) * share[i]; }
    return rune_from_srgb(vec4<f32>(sum, 1.0));
}
