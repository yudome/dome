#version 440
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
	mat4 qt_Matrix;
	float qt_Opacity;
	float angle;
	float extent;
	float pixel;
	float backOpacity;
	float frontHalf;
	float backHalf;
	float ringCount;
	vec4 ink;
};

const vec3 AXIS = vec3(0.506745, 0.405796, 0.760618);
const vec3 RING0 = vec3(1.0, 0.0, 0.0);
const vec3 RING1 = vec3(0.0, 1.0, 0.0);
const vec3 RING2 = vec3(0.577350, -0.577350, 0.577350);
const vec3 RING3 = vec3(0.577350, 0.577350, -0.577350);

vec3 rotateAxis(vec3 v, vec3 a, float th) {
	float c = cos(th);
	float s = sin(th);
	return v * c + cross(a, v) * s + a * dot(a, v) * (1.0 - c);
}

void solveT(float u, float v, float b, float t, out float dist, out float cosT) {
	for (int i = 0; i < 4; i++) {
		float st = sin(t);
		float ct = cos(t);
		float f = (1.0 - b * b) * st * ct + u * b * st - v * ct;
		float fp = (1.0 - b * b) * (ct * ct - st * st) + u * b * ct + v * st;
		float denom = abs(fp) < 1e-4 ? (fp < 0.0 ? -1e-4 : 1e-4) : fp;
		t -= f / denom;
	}
	float eu = b * cos(t);
	float ev = sin(t);
	dist = length(vec2(u - eu, v - ev));
	cosT = cos(t);
}

float shade(float dist, float cosT, float s, float sgn, float frontHalf, float backHalf, float pixel, float backOpacity) {
	float z = clamp(-s * sgn * cosT, -1.0, 1.0);
	float front = 0.5 * (z + 1.0);
	float halfW = mix(backHalf, frontHalf, front);
	float opacity = mix(backOpacity, 1.0, front);
	float cov = 1.0 - smoothstep(halfW - pixel * 0.5, halfW + pixel * 0.5, dist);
	return cov * opacity;
}

float ringInk(vec2 p, vec3 n, float frontHalf, float backHalf, float pixel, float backOpacity) {
	float s = length(n.xy);
	if (s < 0.01) {
		float d = abs(length(p) - 1.0);
		float halfW = mix(backHalf, frontHalf, 0.5);
		float cov = 1.0 - smoothstep(halfW - pixel * 0.5, halfW + pixel * 0.5, d);
		return cov * mix(backOpacity, 1.0, 0.5);
	}
	float c = n.z;
	float b = abs(c);
	vec2 e = n.xy / s;
	vec2 f = vec2(-e.y, e.x);
	float u = dot(p, e);
	float v = dot(p, f);
	float sgn = c < 0.0 ? -1.0 : 1.0;
	if (b < 0.002) b = 0.002;
	float d1, ct1;
	solveT(u, v, b, atan(v, u / b), d1, ct1);
	float ink = shade(d1, ct1, s, sgn, frontHalf, backHalf, pixel, backOpacity);
	if (b < 0.35) {
		float vv = clamp(v, -1.0, 1.0);
		float ang = asin(vv);
		float d2, ct2, d3, ct3;
		solveT(u, v, b, ang, d2, ct2);
		solveT(u, v, b, 3.14159265 - ang, d3, ct3);
		ink = max(ink, max(
			shade(d2, ct2, s, sgn, frontHalf, backHalf, pixel, backOpacity),
			shade(d3, ct3, s, sgn, frontHalf, backHalf, pixel, backOpacity)));
	}
	return ink;
}

void main() {
	vec2 p = (qt_TexCoord0 * 2.0 - 1.0) * extent;
	float th = radians(angle);
	float acc = 0.0;
	if (ringCount > 0.5)
		acc = max(acc, ringInk(p, rotateAxis(RING0, AXIS, th), frontHalf, backHalf, pixel, backOpacity));
	if (ringCount > 1.5)
		acc = max(acc, ringInk(p, rotateAxis(RING1, AXIS, th), frontHalf, backHalf, pixel, backOpacity));
	if (ringCount > 2.5)
		acc = max(acc, ringInk(p, rotateAxis(RING2, AXIS, th), frontHalf, backHalf, pixel, backOpacity));
	if (ringCount > 3.5)
		acc = max(acc, ringInk(p, rotateAxis(RING3, AXIS, th), frontHalf, backHalf, pixel, backOpacity));
	float a = clamp(acc, 0.0, 1.0) * ink.a;
	fragColor = vec4(ink.rgb * a, a) * qt_Opacity;
}
