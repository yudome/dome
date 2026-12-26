@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let grid = u_rune.params[2];
    let part = u_rune.params[3];
    let at = in.uv * u_rune.size * u_rune.scale;
    let below = at.y >= round(part.y * u_rune.scale);
    let start = vec2<f32>(part.x, select(part.z, part.w, below));
    let cell = floor((at / u_rune.scale - start + vec2<f32>(0.5 * (grid.y - grid.x))) / grid.y);
    let slot = u_rune.tex[0].atlas_uv;
    let row = cell.y + select(0.0, grid.z, below);
    if cell.x < 0.0 || cell.y < 0.0 || cell.x >= slot.z || row >= slot.w || (!below && cell.y >= grid.z) { return vec4<f32>(0.0); }
    let low = round((start + cell * grid.y) * u_rune.scale);
    let high = low + max(round(grid.x * u_rune.scale), 1.0);
    if any(at < low) || any(at >= high) { return vec4<f32>(0.0); }
    let dot = textureLoad(t_tex0, vec2<i32>(slot.xy + vec2<f32>(cell.x, row)), 0);
    let ink = select(u_rune.params[1], u_rune.params[0], dot.r > 0.5);
    return rune_from_srgb(vec4<f32>(ink.rgb, ink.a * dot.a));
}
