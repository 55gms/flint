#version 300 es
// DropShadow, Glow and GradientGlow from the blurred alpha (u_blur) and the
// source (u_src). u_offset moves the shadow, in uv. With u_ramp_on, the
// colour comes from the gradient ramp at the shadow's strength.
precision highp float;
in vec2 v_uv;
uniform sampler2D u_src;
uniform sampler2D u_blur;
uniform sampler2D u_ramp;
uniform bool u_ramp_on;
uniform vec4 u_color;
uniform vec2 u_offset;
uniform float u_strength;
uniform bool u_inner;
uniform bool u_knockout;
uniform bool u_composite;
out vec4 o;
float blurred(vec2 uv) {
    if (uv.x < 0.0 || uv.y < 0.0 || uv.x > 1.0 || uv.y > 1.0) return 0.0;
    return texture(u_blur, uv).a;
}
void main() {
    vec4 dest = texture(u_src, v_uv);
    float b = blurred(v_uv - u_offset);
    vec4 color;
    float alpha;
    if (u_inner) {
        alpha = clamp((1.0 - b) * u_strength, 0.0, 1.0);
    } else {
        alpha = clamp(b * u_strength, 0.0, 1.0);
    }
    if (u_ramp_on) {
        vec4 r = texture(u_ramp, vec2((alpha * 255.0 + 0.5) / 256.0, 0.5));
        color = vec4(r.rgb * r.a, r.a);
    } else {
        color = vec4(u_color.rgb, 1.0) * u_color.a * alpha;
    }
    if (u_inner) {
        if (u_knockout || !u_composite) {
            o = color * dest.a;
        } else {
            o = color * dest.a + dest * (1.0 - color.a);
        }
    } else {
        if (u_knockout) {
            o = color * (1.0 - dest.a);
        } else if (u_composite) {
            o = color * (1.0 - dest.a) + dest;
        } else {
            o = color;
        }
    }
}
