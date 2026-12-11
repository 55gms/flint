#version 300 es
// Shapes and bitmaps. Positions are twips; u_matrix maps them to target
// pixels (top-left origin) and u_paint to gradient or texture space.
precision highp float;
layout(location = 0) in vec2 a_pos;
layout(location = 1) in vec4 a_color;
uniform mat3 u_matrix;
uniform mat3 u_paint;
uniform vec2 u_target;
out vec4 v_color;
out vec2 v_uv;
void main() {
    vec3 p = u_matrix * vec3(a_pos, 1.0);
    vec2 clip = p.xy / u_target * 2.0 - 1.0;
    gl_Position = vec4(clip.x, -clip.y, 0.0, 1.0);
    v_color = a_color;
    v_uv = (u_paint * vec3(a_pos, 1.0)).xy;
}
