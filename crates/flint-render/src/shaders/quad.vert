#version 300 es
// A unit quad placed at u_rect (x, y, w, h) in target pixels. v_uv covers
// the source texture with the same top-left orientation as drawing.
precision highp float;
layout(location = 0) in vec2 a_unit;
uniform vec4 u_rect;
uniform vec2 u_target;
uniform vec4 u_srcrect;
out vec2 v_uv;
void main() {
    vec2 px = u_rect.xy + a_unit * u_rect.zw;
    vec2 clip = px / u_target * 2.0 - 1.0;
    gl_Position = vec4(clip.x, -clip.y, 0.0, 1.0);
    vec2 uv = u_srcrect.xy + a_unit * u_srcrect.zw;
    v_uv = vec2(uv.x, 1.0 - uv.y);
}
