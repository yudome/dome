#version 440
layout(location = 0) in vec4 vertex;
layout(location = 1) in vec2 corner;
layout(location = 0) out vec2 p;
layout(std140, binding = 0) uniform buf {
	mat4 qt_Matrix;
	float qt_Opacity;
	float t;
	float voice;
	float open;
	float px;
	float zoom;
	float small;
	float own;
	vec4 wa;
	vec4 wb;
	vec2 look;
	vec2 drift;
	vec4 say;
	vec4 top;
	vec4 low;
	vec4 spot;
	vec4 dark;
};

void main() {
	p = corner;
	gl_Position = qt_Matrix * vertex;
}
