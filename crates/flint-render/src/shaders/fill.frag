#version 300 es
// u_kind: 0 solid (vertex colour), 1 linear, 2 radial, 3 focal gradient,
// 4 bitmap. Gradients read a 256x1 ramp of straight colours; bitmaps are
// premultiplied. The colour transform works on straight colour; the output
// is premultiplied.
precision highp float;
in vec4 v_color;
in vec2 v_uv;
uniform int u_kind;
uniform int u_spread;
uniform float u_focal;
uniform sampler2D u_tex;
uniform vec4 u_mult;
uniform vec4 u_add;
uniform bool u_plain;
out vec4 o;

float spread(float t) {
    if (u_spread == 1) {
        float f = mod(t, 2.0);
        return f > 1.0 ? 2.0 - f : f;
    } else if (u_spread == 2) {
        return fract(t);
    }
    return clamp(t, 0.0, 1.0);
}

void main() {
    vec4 c;
    if (u_kind == 0) {
        c = v_color;
    } else if (u_kind == 4) {
        vec4 t = texture(u_tex, v_uv);
        if (u_plain) {
            o = t;
            return;
        }
        c = t.a > 0.0 ? vec4(t.rgb / t.a, t.a) : vec4(0.0);
    } else {
        float t;
        if (u_kind == 1) {
            t = (v_uv.x + 1.0) * 0.5;
        } else if (u_kind == 2) {
            t = length(v_uv);
        } else {
            vec2 f = vec2(u_focal, 0.0);
            vec2 d = v_uv - f;
            float a = dot(d, d);
            float b = dot(f, d);
            float cc = dot(f, f) - 1.0;
            float s = (-b + sqrt(max(b * b - a * cc, 0.0))) / max(a, 1e-9);
            t = s > 0.0 ? 1.0 / s : 1.0;
        }
        t = spread(t);
        c = texture(u_tex, vec2((t * 255.0 + 0.5) / 256.0, 0.5));
    }
    if (u_plain) {
        o = vec4(c.rgb * c.a, c.a);
        return;
    }
    c = clamp(c * u_mult + u_add, 0.0, 1.0);
    o = vec4(c.rgb * c.a, c.a);
}
