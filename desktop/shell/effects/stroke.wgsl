@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let start = u_rune.params[1].xy;
    let along = (u_rune.params[1].zw - start) * u_rune.params[3].x;
    let at = in.uv * u_rune.size - start;
    let share = clamp(dot(at, along) / max(dot(along, along), 0.0001), 0.0, 1.0);
    let away = distance(at, along * share) - 0.5 * u_rune.params[2].x;
    let ink = u_rune.params[0];
    return rune_from_srgb(vec4<f32>(ink.rgb, ink.a * clamp(0.5 - away * u_rune.scale, 0.0, 1.0)));
}
