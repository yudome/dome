@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let c = rune_tex0(in.uv);
    return vec4<f32>(c.g, c.r, c.b, c.a);
}
