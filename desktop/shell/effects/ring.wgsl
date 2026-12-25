@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let ink = u_rune.params[0];
    let share = clamp(u_rune.params[1].x, 0.0, 1.0);
    let wide = u_rune.params[1].y;
    let at = (in.uv - 0.5) * u_rune.size;
    let far = min(u_rune.size.x, u_rune.size.y) * 0.5 - wide * 0.5;
    let turn = fract(atan2(at.x, -at.y) / radians(360.0) + 1.0);
    let end = share * radians(360.0);
    let caps = min(distance(at, vec2<f32>(0.0, -far)), distance(at, vec2<f32>(sin(end), -cos(end)) * far));
    let away = select(caps, abs(length(at) - far), turn <= share);
    let cover = clamp((wide * 0.5 - away) * u_rune.scale + 0.5, 0.0, 1.0) * step(0.0001, share);
    if cover <= 0.0 { return vec4<f32>(0.0); }
    return rune_from_srgb(vec4<f32>(ink.rgb, cover));
}
