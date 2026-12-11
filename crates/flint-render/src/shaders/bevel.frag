#version 300 es
// Bevel and GradientBevel: the blurred alpha sampled on both sides of each
// pixel along the light's angle. u_type: 0 outer, 1 inner, 2 full.
precision highp float;
in vec2 v_uv;
uniform sampler2D u_src;
uniform sampler2D u_blur;
uniform sampler2D u_ramp;
uniform bool u_ramp_on;
uniform vec4 u_highlight;
uniform vec4 u_shadow;
uniform vec2 u_offset;
uniform float u_strength;
uniform int u_type;
uniform bool u_knockout;
out vec4 o;
float blurred(vec2 uv) {
    if (uv.x < 0.0 || uv.y < 0.0 || uv.x > 1.0 || uv.y > 1.0) return 0.0;
    return texture(u_blur, uv).a;
}
void main() {
    vec4 dest = texture(u_src, v_uv);
    float diff = blurred(v_uv + u_offset) - blurred(v_uv - u_offset);
    vec4 glow;
    if (u_ramp_on) {
        float t = clamp(0.5 - diff * u_strength * 0.5, 0.0, 1.0);
        vec4 r = texture(u_ramp, vec2((t * 255.0 + 0.5) / 256.0, 0.5));
        glow = vec4(r.rgb * r.a, r.a);
    } else {
        float h = clamp(diff * u_strength, 0.0, 1.0);
        float s = clamp(-diff * u_strength, 0.0, 1.0);
        glow = u_highlight * h + u_shadow * s;
    }
    if (u_type == 2) {
        o = u_knockout ? glow : dest - dest * glow.a + glow;
    } else if (u_type == 1) {
        o = u_knockout ? glow * dest.a : glow * dest.a + dest * (1.0 - glow.a);
    } else {
        o = u_knockout ? glow - glow * dest.a : dest + glow - glow * dest.a;
    }
}
