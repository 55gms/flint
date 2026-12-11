#version 300 es
// One direction of a box blur u_size pixels wide (fractional edges), as
// Flash's blur passes.
precision highp float;
in vec2 v_uv;
uniform sampler2D u_src;
uniform vec2 u_step;
uniform float u_size;
out vec4 o;
void main() {
    float r = (u_size - 1.0) * 0.5;
    int n = int(ceil(r));
    vec4 sum = vec4(0.0);
    float total = 0.0;
    for (int i = -n; i <= n; i++) {
        float w = clamp(r + 1.0 - abs(float(i)), 0.0, 1.0);
        sum += texture(u_src, v_uv + u_step * float(i)) * w;
        total += w;
    }
    o = sum / max(total, 1e-6);
}
