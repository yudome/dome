@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let head = fract(u_rune.time * 0.7) * 1.5 - 0.25;
    let near = 1.0 - smoothstep(0.0, 0.25, abs(in.uv.x - head));
    let ink = u_rune.params[0];
    return rune_from_srgb(vec4<f32>(ink.rgb, ink.a * near));
}
