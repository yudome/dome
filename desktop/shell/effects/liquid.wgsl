fn curve(t: f32, run: f32, band: f32) -> vec2<f32> {
    let u = 1.0 - t;
    let mid = 3.0 * u * t * 0.5 * run;
    return vec2<f32>(t * t * t * run + mid, band * (t * t * t + 3.0 * u * t * t));
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let fill = u_rune.params[0];
    let run = min(u_rune.params[1].x, u_rune.size.x);
    let amount = clamp(u_rune.params[2].x, 0.0, 1.0);
    let band = u_rune.size.y * amount;
    let at = in.uv * u_rune.size;
    var near = band - at.y;
    if at.x < run {
        var low = 0.0;
        var high = 1.0;
        for (var i = 0; i < 18; i++) {
            let mid = 0.5 * (low + high);
            if curve(mid, run, band).x < at.x { low = mid; } else { high = mid; }
        }
        let t = 0.5 * (low + high);
        let step = 0.002;
        let ahead = curve(min(t + step, 1.0), run, band) - curve(max(t - step, 0.0), run, band);
        near = (curve(t, run, band).y - at.y) * ahead.x / max(length(ahead), 0.00001);
    }
    let cover = clamp(near * u_rune.scale + 0.5, 0.0, 1.0) * fill.a * step(0.0001, amount);
    let share = clamp((amount - 0.72) / 0.28, 0.0, 1.0);
    let seen = share * share * (3.0 - 2.0 * share);
    let words = rune_sample_srgb(in.uv);
    let ink = words.a * seen;
    let whole = ink + cover * (1.0 - ink);
    if whole <= 0.0 { return vec4<f32>(0.0); }
    return rune_from_srgb(vec4<f32>((words.rgb * ink + fill.rgb * cover * (1.0 - ink)) / whole, whole));
}
