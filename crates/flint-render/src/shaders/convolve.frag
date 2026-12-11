#version 300 es
// ConvolutionFilter: up to 7x7, on straight colour.
precision highp float;
in vec2 v_uv;
uniform sampler2D u_src;
uniform vec2 u_texel;
uniform ivec2 u_size;
uniform float u_k[49];
uniform float u_divisor;
uniform float u_bias;
uniform bool u_clamp;
uniform bool u_keep_alpha;
uniform vec4 u_default;
out vec4 o;
vec4 fetch(vec2 uv) {
    if (!u_clamp && (uv.x < 0.0 || uv.y < 0.0 || uv.x > 1.0 || uv.y > 1.0)) {
        return u_default;
    }
    vec4 p = texture(u_src, clamp(uv, vec2(0.0), vec2(1.0)));
    return p.a > 0.0 ? vec4(p.rgb / p.a, p.a) : vec4(0.0);
}
void main() {
    vec4 sum = vec4(0.0);
    ivec2 h = u_size / 2;
    for (int y = 0; y < u_size.y; y++) {
        for (int x = 0; x < u_size.x; x++) {
            vec2 off = vec2(float(x - h.x), float(h.y - y)) * u_texel;
            sum += fetch(v_uv + off) * u_k[y * u_size.x + x];
        }
    }
    vec4 c = sum / u_divisor + u_bias / 255.0;
    vec4 src = fetch(v_uv);
    if (u_keep_alpha) {
        c.a = src.a;
    }
    c = clamp(c, 0.0, 1.0);
    o = vec4(c.rgb * c.a, c.a);
}
