fn fs_main_color(uv: vec2<f32>) -> vec3<f32> {
    let low = rune_srgb_to_linear(u_rune.params[0].rgb);
    let high = rune_srgb_to_linear(u_rune.params[1].rgb);
    let ridge = 0.62 + 0.06 * sin(uv.x * 5.0 + 0.6) + 0.03 * sin(uv.x * 13.0);
    let sky = mix(high * 0.55, low, smoothstep(0.0, 0.8, uv.y));
    let glow = high * 0.35 * exp(-8.0 * distance(uv, vec2<f32>(0.7, 0.5)));
    return mix(sky + glow, low * 0.7, smoothstep(-0.002, 0.002, uv.y - ridge));
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    return vec4<f32>(fs_main_color(in.uv), 1.0);
}
