fn noise(a: f32, b: f32, c: f32) -> f32 { return fract(sin(a * 127.1 + b * 311.7 + c * 74.7) * 43758.5453); }

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let way = u_rune.params[2].x;
    let phase = u_rune.params[3].x * 0.04 * (4.0 + min(u_rune.params[2].y, 60.0) / 3.0);
    let rows = 4.0;
    let span = 2.0;
    let pitch = u_rune.size.y / rows;
    let columns = max(1.0, floor(u_rune.size.x / pitch));
    let drift = phase * 0.08 * way;
    var mean = 0.0;
    for (var i = 0.0; i < columns; i += 1.0) { mean += sin(i * 1.4 + drift); }
    mean /= columns;
    let run = columns + span * 2.0;
    let ahead = phase % run - span;
    let head = select(ahead, columns - 1.0 - ahead, way < 0.0);
    let at = in.uv * u_rune.size / pitch;
    let column = floor(at.x);
    if column >= columns { return vec4<f32>(0.0); }
    let row = floor((rows - 1.0) * 0.5 + rows * 0.35 * (sin(column * 1.4 + drift) - mean) + 0.5);
    let near = select(abs(column - head) / span, 1.0, way == 0.0);
    let hot = near < 1.0 && noise(column, row, floor(phase / 2.0) + 7.0) > near;
    let away = (distance(at, vec2<f32>(column + 0.5, row + 0.5)) - 0.475) * pitch;
    let ink = select(u_rune.params[1], u_rune.params[0], hot);
    return rune_from_srgb(vec4<f32>(ink.rgb, ink.a * clamp(0.5 - away * u_rune.scale, 0.0, 1.0)));
}
