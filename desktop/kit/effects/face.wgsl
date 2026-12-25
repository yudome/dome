fn P(i: u32) -> vec4<f32> { return u_rune.params[i]; }
fn t() -> f32 { return P(0u).x; }
fn voice() -> f32 { return P(0u).y; }
fn lids() -> f32 { return P(0u).z; }
fn zoom() -> f32 { return P(4u).w; }
fn small() -> f32 {
    if (P(1u).x >= 0.0) { return P(1u).x; }
    if (zoom() > 0.9) { return 0.0; }
    let size = min(u_rune.size.x, u_rune.size.y);
    if (size <= 44.0) { return clamp(1.5 - size / 44.0, 0.5, 1.0); }
    return clamp((120.0 - size) / 152.0, 0.0, 0.5);
}
fn lean() -> f32 { return P(1u).w; }
fn look() -> vec2<f32> { return P(1u).yz; }
fn rot(a: f32) -> mat2x2<f32> { return mat2x2<f32>(cos(a), -sin(a), sin(a), cos(a)); }
fn join(a: f32, b: f32, k: f32) -> f32 { let h = max(k - abs(a - b), 0.0) / k; return min(a, b) - h * h * k * 0.25; }
fn over(o: vec4<f32>, c: vec3<f32>, a: f32) -> vec4<f32> { return vec4<f32>(c * a + o.rgb * (1.0 - a), a + o.a * (1.0 - a)); }
fn box(q: vec2<f32>, h: vec2<f32>, r: f32) -> f32 { let e = abs(q) - h + r; return length(max(e, vec2<f32>(0.0))) + min(max(e.x, e.y), 0.0) - r; }
fn pill(q: vec2<f32>, h: vec2<f32>) -> f32 { return box(q, h, min(h.x, h.y)); }
fn oval(q: vec2<f32>, h: vec2<f32>) -> f32 { let a = length(q / h); let b = length(q / (h * h)); return a * (a - 1.0) / max(b, 0.001); }
fn wrap(a: f32, n: f32) -> f32 { return a - n * floor(a / n); }
fn gon(q: vec2<f32>) -> f32 {
    let n = 1.2566371;
    let a = wrap(atan2(q.x, q.y) + n * 0.5, n) - n * 0.5;
    let l = length(q);
    let v = vec2<f32>(abs(l * sin(a)), l * cos(a));
    let c = vec2<f32>(0.0, 0.35);
    let u = vec2<f32>(sin(n), cos(n)) * 0.35 - c;
    let k = v - c;
    let h = clamp(dot(k, u) / dot(u, u), 0.0, 1.0);
    return length(k - u * h) * sign(u.x * k.y - u.y * k.x) - 0.145;
}
fn pointer(q: vec2<f32>) -> f32 {
    var v = array<vec2<f32>, 7>(vec2<f32>(-0.115, 0.19), vec2<f32>(-0.115, -0.115), vec2<f32>(-0.047, -0.058), vec2<f32>(0.004, -0.175), vec2<f32>(0.058, -0.15), vec2<f32>(0.009, -0.036), vec2<f32>(0.1, -0.03));
    var d = 1.0;
    var s = 1.0;
    for (var i = 0u; i < 7u; i++) {
    let a = v[i];
    let b = v[(i + 1u) % 7u];
    let e = b - a;
    let w = q - a;
    let u = w - e * clamp(dot(w, e) / dot(e, e), 0.0, 1.0);
    d = min(d, dot(u, u));
    let x = q.y >= a.y;
    let y = q.y < b.y;
    let z = e.x * w.y > e.y * w.x;
    if ((x && y && z) || (!x && !y && !z)) { s = -s; }
    }
    return s * sqrt(d) - 0.026;
}
fn skin(q: vec2<f32>) -> f32 {
    let wa = P(2u);
    let wb = P(3u);
    let a = atan2(q.y, q.x);
    let l = length(q);
    var d = wa.x * oval(q, vec2<f32>(0.462, 0.468) + 0.006 * vec2<f32>(sin(t() * 1.6), -sin(t() * 1.6))) + wb.z * (l - 0.462);
    d += wa.y * (l - 0.46 - 0.05 * voice() * sin(a * 5.0 - t() * 5.0) - 0.034 * voice() * sin(a * 3.0 + t() * 7.0) - 0.008 * sin(a * 3.0 + t() * 1.3));
    d += wa.z * (l - 0.445 - 0.036 * sin(a * 3.0 + t() * 2.2) - 0.024 * sin(a * 2.0 - t() * 2.9));
    d += wa.w * gon(q * rot(t() * 1.9));
    d += wb.x * join(box(q - vec2<f32>(0.0, 0.055), vec2<f32>(0.475, 0.375), 0.33), box((q - vec2<f32>(-0.235, -0.31)) * rot(-0.62), vec2<f32>(0.062, 0.17), 0.055), 0.13);
    d += wb.y * (-join(-oval(q - vec2<f32>(0.0, -0.13), vec2<f32>(0.5, 0.39)), q.y + 0.41, 0.14));
    d += wb.w * box(q, vec2<f32>(0.445), 0.175);
    return d;
}
fn smile(c: vec2<f32>, r: f32, k: f32) -> f32 { return select(length(vec2<f32>(abs(c.x) - r, c.y)), abs(length(c) - r), c.y > 0.0) - k; }
fn eyes(q: vec2<f32>) -> f32 {
    let wa = P(2u);
    let wb = P(3u);
    let o = q - look() * 0.055;
    let s = sign(o.x);
    let x = abs(o.x);
    var d = wa.x * pill(vec2<f32>(x - 0.165, o.y - 0.03), vec2<f32>(0.096, 0.185 * lids()));
    d += wa.y * pill(vec2<f32>(x - 0.172, o.y - 0.03), vec2<f32>(0.09, (0.142 + voice() * 0.035) * lids()));
    let roll = vec2<f32>(cos(t() * 2.4), sin(t() * 2.4)) * vec2<f32>(0.055, 0.05);
    d += wa.z * oval(vec2<f32>(abs(q.x - roll.x) - 0.165, q.y - 0.06 - roll.y), vec2<f32>(0.122, 0.122 * mix(0.12, 1.0, lids())));
    let c = vec2<f32>(abs(q.x - 0.07 * sin(t() * 2.7)) - 0.17, q.y - 0.02);
    d += wa.w * max(length(c) - 0.118, dot(c, normalize(vec2<f32>(0.05, 1.0))) - 0.052);
    d += wb.x * pill(vec2<f32>(x - 0.165, o.y - 0.07 - s * 0.026), vec2<f32>(0.08, (0.128 + s * 0.026) * lids()));
    d += wb.y * pill(vec2<f32>(x - 0.175, o.y + 0.1) * rot(0.5), vec2<f32>(0.1, 0.04));
    let m = vec2<f32>(q.x, q.y + 0.075);
    d += wb.z * min(smile(vec2<f32>(x - 0.2, o.y - 0.045), 0.082, 0.033), max(length(m * vec2<f32>(0.86, 1.0)) - 0.105, m.y) - 0.018);
    d += wb.w * pointer((q - look() * 0.06 - vec2<f32>(0.012, -0.012)) * rot(lean() * 0.35) / 1.32) * 1.32;
    return d - small() * 0.012;
}
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let p = vec2<f32>(in.uv.x * 2.0 - 1.0, 1.0 - in.uv.y * 2.0);
    let px = 2.1 / u_rune.pixel_size.x * zoom();
    let wb = P(3u);
    let top = P(4u).rgb;
    let low = P(5u).rgb;
    let spot = P(6u).rgb;
    let dark = P(7u).rgb;
    let white = vec3<f32>(1.0);
    let say = P(8u);
    var q = p * zoom() - look() * vec2<f32>(0.035, 0.02);
    let hop = abs(sin(t() * 4.6));
    let land = 1.0 - smoothstep(0.0, 0.45, hop);
    q = mix(q, vec2<f32>(q.x / (1.0 + 0.07 * land - 0.03 * hop), (q.y + 0.03 - 0.05 * hop) / (1.0 - 0.09 * land + 0.03 * hop)), wb.z);
    q = mix(q, q * rot(0.09 * sin(t() * 4.6)), wb.z);
    let d = skin(q);
    let body = 1.0 - smoothstep(-px, px, d);
    let eye = 1.0 - smoothstep(-px, px, eyes(q));
    let big = 1.0 - small();
    let shade = 0.3 * exp(-max(skin(q + vec2<f32>(0.0, 0.055)), 0.0) * 11.0) * (1.0 - smoothstep(0.75, 1.0, length(p))) * (1.0 - body) * step(0.9, zoom());
    var o = vec4<f32>(vec3<f32>(0.02, 0.12, 0.16) * shade, shade);
    let tinted = clamp(wb.x * say.a + wb.y, 0.0, 1.0);
    let lift = smoothstep(-0.34, 0.26, q.y + 0.05 * sin(q.x * 5.0 + t() * 0.9));
    let glow = q - vec2<f32>(0.03, -0.22);
    var core = mix(mix(low, top, lift), spot, exp(-dot(glow, glow) * 30.0) * 0.6);
    let hue = mix(say.rgb, vec3<f32>(1.0, 0.36, 0.36), wb.y / max(0.001, wb.x + wb.y));
    core = mix(core, mix(hue * vec3<f32>(0.86, 0.88, 0.9), mix(hue, white, 0.22), lift), tinted);
    let milk = smoothstep(-0.235 - 0.025 * sin(q.x * 6.0 + q.y * 4.0 + t() * 0.8), 0.012, d);
    o = over(o, mix(core, mix(mix(top, white, 0.86), mix(hue, white, 0.84), tinted), pow(milk, 1.7) * mix(1.0, 0.8, small())), body);
    o = over(o, mix(mix(low, top, 0.25), hue * 0.7, tinted), (1.0 - smoothstep(0.0, 0.011, abs(d + 0.005))) * 0.7 * big);
    let ch = vec2<f32>(abs(q.x) - 0.31, q.y + 0.075) / vec2<f32>(0.095, 0.062);
    o = over(o, vec3<f32>(1.0, 0.42, 0.55), exp(-dot(ch, ch) * 1.3) * 0.75 * wb.z * body);
    o = over(o, mix(mix(dark, mix(dark, low, 0.3), smoothstep(-0.16, 0.2, q.y)), vec3<f32>(0.04, 0.05, 0.1), tinted), eye * body);
    let tg = (q - vec2<f32>(0.0, -0.185)) / vec2<f32>(0.07, 0.045);
    o = over(o, vec3<f32>(1.0, 0.42, 0.5), (1.0 - smoothstep(0.8, 1.1, length(tg))) * (1.0 - smoothstep(-px, px, eyes(q) + 0.012)) * wb.z * big);
    return rune_from_srgb(vec4<f32>(o.rgb / max(o.a, 0.0001), o.a));
}
