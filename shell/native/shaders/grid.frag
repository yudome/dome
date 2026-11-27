#version 440
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
	mat4 qt_Matrix;
	float qt_Opacity;
	vec2 grid;
	vec2 atlasGrid;
	vec2 glyphPx;
	vec4 back;
	vec4 tint;
};
layout(binding = 1) uniform sampler2D cells;
layout(binding = 2) uniform sampler2D atlas;

void main() {
	vec2 at = qt_TexCoord0 * grid;
	vec2 cell = clamp(floor(at), vec2(0.0), grid - 1.0);
	vec2 local = clamp(fract(at), 0.5 / glyphPx, 1.0 - 0.5 / glyphPx);
	vec2 texel = vec2(1.0 / (grid.x * 3.0), 1.0 / grid.y);
	float v = (cell.y + 0.5) * texel.y;
	vec3 fg = texture(cells, vec2((cell.x * 3.0 + 0.5) * texel.x, v)).rgb;
	vec3 bg = texture(cells, vec2((cell.x * 3.0 + 1.5) * texel.x, v)).rgb;
	vec3 meta = texture(cells, vec2((cell.x * 3.0 + 2.5) * texel.x, v)).rgb;
	float glyph = floor(meta.r * 255.0 + 0.5) + floor(meta.g * 255.0 + 0.5) * 256.0;
	float flags = floor(meta.b * 255.0 + 0.5);
	if (flags >= 128.0) bg = back.rgb;
	vec2 slot = vec2(mod(glyph, atlasGrid.x), floor(glyph / atlasGrid.x));
	float ink = mod(flags, 128.0) >= 64.0 ? 0.0 : texture(atlas, (slot + local) / atlasGrid).a;
	if (tint.a > 0.0) fg = tint.rgb * max(max(fg.r, fg.g), fg.b);
	fragColor = vec4(mix(bg, fg, ink), 1.0) * qt_Opacity;
}
