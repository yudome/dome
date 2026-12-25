@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let dot_size = u_rune.params[2].x;
    let step_size = dot_size + u_rune.params[2].y;
    let waving = u_rune.params[2].z > 0.5;
    let running = u_rune.params[2].w > 0.5;
    let side = dot_size + 2.0 * step_size;
    let start = round((u_rune.size - vec2<f32>(side)) * 0.5);
    let at = in.uv * u_rune.size - start;
    let cell = clamp(floor((at + 0.5 * (step_size - dot_size)) / step_size), vec2<f32>(0.0), vec2<f32>(2.0));
    let index = i32(cell.y) * 3 + i32(cell.x);
    var ring = array<i32, 8>(0, 1, 2, 5, 8, 7, 6, 3);
    let shown = index < 3 || index == 4 || index == 7;
    let lit = select(running && shown, ring[i32(u_rune.params[3].x) % 8] == index, waving);
    let away = distance(at, cell * step_size + 0.5 * dot_size) - 0.5 * dot_size;
    let cover = clamp(0.5 - away * u_rune.scale, 0.0, 1.0);
    let ink = select(u_rune.params[1], u_rune.params[0], lit);
    return rune_from_srgb(vec4<f32>(ink.rgb, ink.a * cover));
}
