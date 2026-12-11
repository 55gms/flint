#version 300 es
// Composites a premultiplied layer. Mode 0 copies it (the GL blend state
// does the rest); the others combine it with a copy of the backdrop:
// 1 difference, 2 invert, 3 alpha, 4 erase, 5 overlay, 6 hard light.
precision highp float;
in vec2 v_uv;
uniform sampler2D u_src;
uniform sampler2D u_dst;
uniform int u_mode;
out vec4 o;

vec3 straight(vec4 c) { return c.a > 0.0 ? c.rgb / c.a : vec3(0.0); }

vec3 overlay(vec3 s, vec3 d) {
    return mix(2.0 * s * d, 1.0 - 2.0 * (1.0 - s) * (1.0 - d), step(0.5, d));
}

void main() {
    vec4 s = texture(u_src, v_uv);
    if (u_mode == 0) {
        o = s;
        return;
    }
    vec4 d = texture(u_dst, v_uv);
    if (u_mode == 2) {
        o = vec4(mix(d.rgb, d.a - d.rgb, s.a), d.a);
        return;
    }
    if (u_mode == 3) {
        o = d * s.a;
        return;
    }
    if (u_mode == 4) {
        o = d * (1.0 - s.a);
        return;
    }
    vec3 cs = straight(s);
    vec3 cd = straight(d);
    vec3 b;
    if (u_mode == 1) {
        b = abs(cs - cd);
    } else if (u_mode == 5) {
        b = overlay(cs, cd);
    } else {
        b = overlay(cd, cs);
    }
    vec3 rgb = (1.0 - d.a) * s.rgb + (1.0 - s.a) * d.rgb + s.a * d.a * b;
    o = vec4(rgb, s.a + d.a - s.a * d.a);
}
