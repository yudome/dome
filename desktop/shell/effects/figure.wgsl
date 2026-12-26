fn edge(angle: f32, half_size: vec2<f32>, power: f32) -> vec2<f32> {
    let way = vec2<f32>(sin(angle), -cos(angle));
    let far = pow(pow(abs(way.x), power) + pow(abs(way.y), power), -1.0 / power);
    return way * far * half_size;
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let ink = u_rune.params[0];
    let half_size = u_rune.params[1].xy;
    let lobes = u_rune.params[1].z;
    let depth = min(0.9, u_rune.params[1].w * max(0.0, u_rune.params[2].x));
    let power = max(0.2, u_rune.params[3].x);
    let from = (in.uv - 0.5) * u_rune.size;
    let turn = 6.283185307;
    let steps = 96;
    let unit = from / half_size;
    var angle = atan2(unit.x, -unit.y);
    if angle < 0.0 { angle += turn; }
    var whole = 0.0;
    var part = 0.0;
    if depth > 0.0 {
        var last = edge(0.0, half_size, power);
        for (var i = 1; i <= steps; i++) {
            let at = f32(i) / f32(steps) * turn;
            let next = edge(at, half_size, power);
            let long = distance(last, next);
            part += long * clamp((angle - (at - turn / f32(steps))) / (turn / f32(steps)), 0.0, 1.0);
            whole += long;
            last = next;
        }
    }
    let phase = select(0.0, part / max(whole, 0.0001), depth > 0.0) * lobes + 0.5;
    let wave = 1.0 - depth * (0.5 - 0.5 * cos(turn * phase));
    let shape = pow(pow(abs(unit.x), power) + pow(abs(unit.y), power), 1.0 / power) - wave;
    let slope = max(length(vec2<f32>(dpdx(shape), dpdy(shape))), 0.0001);
    return rune_from_srgb(vec4<f32>(ink.rgb, ink.a * clamp(0.5 - shape / slope, 0.0, 1.0)));
}
