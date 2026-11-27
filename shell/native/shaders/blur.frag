#version 440
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;
layout(std140, binding = 0) uniform buf {
	mat4 qt_Matrix;
	float qt_Opacity;
	vec2 delta;
};
layout(binding = 1) uniform sampler2D source;

void main() {
	vec3 sum = texture(source, qt_TexCoord0).rgb * 0.2270;
	sum += (texture(source, qt_TexCoord0 + delta * 1.3846).rgb + texture(source, qt_TexCoord0 - delta * 1.3846).rgb) * 0.3162;
	sum += (texture(source, qt_TexCoord0 + delta * 3.2308).rgb + texture(source, qt_TexCoord0 - delta * 3.2308).rgb) * 0.0703;
	fragColor = vec4(sum, 1.0) * qt_Opacity;
}
