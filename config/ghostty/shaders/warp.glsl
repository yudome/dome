const float DURATION = 0.18;
const float LEAD = 0.85;
const float MIN_JUMP = 1.5;
const float THICKNESS = 0.9;
const float SOFTNESS = 1.0;
const float OPACITY = 0.9;

float ease(float x) {
    return x >= 1.0 ? 1.0 : 1.0 - pow(2.0, -10.0 * x);
}

vec3 toLinear(vec3 c) {
    return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(vec3(0.04045), c));
}

float sdBox(vec2 p, vec2 c, vec2 h) {
    vec2 d = abs(p - c) - h;
    return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0);
}

float sdQuad(vec2 p, vec2 v[4]) {
    float d = dot(p - v[0], p - v[0]);
    float s = 1.0;
    for (int i = 0, j = 3; i < 4; j = i, i++) {
        vec2 e = v[j] - v[i];
        vec2 w = p - v[i];
        vec2 b = w - e * clamp(dot(w, e) / dot(e, e), 0.0, 1.0);
        d = min(d, dot(b, b));
        bvec3 c = bvec3(p.y >= v[i].y, p.y < v[j].y, e.x * w.y > e.y * w.x);
        if (all(c) || all(not(c))) s = -s;
    }
    return s * sqrt(d);
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    fragColor = texture(iChannel0, fragCoord / iResolution.xy);

    vec2 curC = iCurrentCursor.xy + vec2(0.5, -0.5) * iCurrentCursor.zw;
    vec2 prevC = iPreviousCursor.xy + vec2(0.5, -0.5) * iPreviousCursor.zw;
    vec2 move = curC - prevC;
    float t = iTime - iTimeCursorChange;

    if (t >= DURATION || length(move) < MIN_JUMP * iCurrentCursor.w) return;

    vec2 shrink = vec2(THICKNESS, 1.0);
    vec2 curH = 0.5 * iCurrentCursor.zw * shrink;
    vec2 prevH = 0.5 * iPreviousCursor.zw * shrink;
    vec2 dir = normalize(move);

    const vec2 corner[4] = vec2[4](vec2(-1, 1), vec2(1, 1), vec2(1, -1), vec2(-1, -1));
    vec2 v[4];
    for (int i = 0; i < 4; i++) {
        float lead = dot(normalize(corner[i]), dir) * 0.5 + 0.5;
        float dur = DURATION * mix(1.0, 1.0 - LEAD, lead);
        float k = ease(clamp(t / dur, 0.0, 1.0));
        v[i] = mix(prevC + corner[i] * prevH, curC + corner[i] * curH, k);
    }

    float d = sdQuad(fragCoord, v);
    float a = OPACITY * iCurrentCursorColor.a * (1.0 - smoothstep(-SOFTNESS, SOFTNESS, d));
    a *= step(0.0, sdBox(fragCoord, curC, 0.5 * iCurrentCursor.zw));

    fragColor.rgb = mix(fragColor.rgb, toLinear(iCurrentCursorColor.rgb), a);
}
