fn stop(i: i32) -> vec4<f32> {
    var at = array<f32, 13>(0.0, 0.104, 0.125, 0.146, 0.1875, 0.229, 0.25, 0.271, 0.3125, 0.354, 0.396, 0.4375, 0.5);
    var ink = array<i32, 13>(0, 0, 1, 2, 3, 4, 5, 4, 3, 6, 0, 0, 0);
    return vec4<f32>(u_rune.params[ink[i]].rgb, at[i]);
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let ring = u_rune.params[7].x;
    let radius = u_rune.params[7].y;
    let at = in.uv * u_rune.size;
    let middle = vec2<f32>(u_rune.size.x * 0.5, radius + ring * 0.5);
    let away = at - middle;
    let cover = clamp(0.5 - (abs(length(away) - radius) - ring * 0.5) * u_rune.scale, 0.0, 1.0) * clamp(0.5 - away.y * u_rune.scale, 0.0, 1.0);
    if cover <= 0.0 { return vec4<f32>(0.0); }
    let turn = clamp(atan2(max(-away.y, 0.0), away.x) / 6.28318531, 0.0, 0.5);
    var ink = stop(0).rgb;
    for (var i = 1; i < 13; i += 1) {
        let low = stop(i - 1);
        let high = stop(i);
        if turn >= low.w { ink = mix(low.rgb, high.rgb, clamp((turn - low.w) / (high.w - low.w), 0.0, 1.0)); }
    }
    return rune_from_srgb(vec4<f32>(ink, cover));
}
