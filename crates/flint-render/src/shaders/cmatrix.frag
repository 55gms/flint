#version 300 es
// ColorMatrixFilter: a 4x5 matrix on straight colour, offsets in 0..255.
precision highp float;
in vec2 v_uv;
uniform sampler2D u_src;
uniform mat4 u_m;
uniform vec4 u_off;
out vec4 o;
void main() {
    vec4 p = texture(u_src, v_uv);
    vec4 c = p.a > 0.0 ? vec4(p.rgb / p.a, p.a) : vec4(0.0);
    c = clamp(u_m * c + u_off, 0.0, 1.0);
    o = vec4(c.rgb * c.a, c.a);
}
