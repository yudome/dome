fn lit(uv: vec2<f32>) -> vec3<f32> {
    let c = rune_sample_srgb(clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0))).rgb;
    return c * smoothstep(u_rune.params[0].y, 1.0, dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)));
}

fn spread(uv: vec2<f32>, by: vec2<f32>) -> vec3<f32> {
    var way = array<f32, 5>(-3.2308, -1.3846, 0.0, 1.3846, 3.2308);
    var share = array<f32, 5>(0.0703, 0.3162, 0.2270, 0.3162, 0.0703);
    var sum = vec3<f32>(0.0);
    for (var y = 0; y < 5; y++) {
        for (var x = 0; x < 5; x++) { sum += lit(uv + vec2<f32>(way[x], way[y]) * by) * share[x] * share[y]; }
    }
    return sum;
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let c = rune_sample_srgb(in.uv);
    let point = 1.0 / u_rune.size;
    let glow = spread(in.uv, point * 2.0) + spread(in.uv, point * 4.5);
    return rune_from_srgb(vec4<f32>(min(c.rgb + glow * u_rune.params[0].x, vec3<f32>(1.0)), c.a));
}
