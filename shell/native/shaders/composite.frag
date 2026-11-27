#version 440
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
	mat4 qt_Matrix;
	float qt_Opacity;
	float strength;
};
layout(binding = 1) uniform sampler2D source;
layout(binding = 2) uniform sampler2D bloom;
layout(binding = 3) uniform sampler2D wide;

void main() {
	vec3 base = texture(source, qt_TexCoord0).rgb;
	vec3 glow = texture(bloom, qt_TexCoord0).rgb + texture(wide, qt_TexCoord0).rgb;
	fragColor = vec4(base + glow * strength, 1.0) * qt_Opacity;
}
