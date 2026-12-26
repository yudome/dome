@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let c = rune_sample_srgb(in.uv);
    let ink = u_rune.params[0];
    return rune_from_srgb(vec4<f32>(ink.rgb * max(max(c.r, c.g), c.b), c.a));
}
