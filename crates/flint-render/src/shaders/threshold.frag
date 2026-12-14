#version 300 es
// BitmapData textures have row zero at GL's bottom edge. Pass 0 edits the
// destination, pass 1 counts hits in 4x4 tiles, later passes sum those tiles.
precision highp float;
precision highp int;
uniform highp sampler2D u_src;
uniform int u_pass;
uniform int u_op;
uniform uint u_threshold;
uniform uint u_mask;
uniform bool u_copy;
uniform bool u_opaque;
uniform vec4 u_color;
uniform ivec2 u_offset;
uniform ivec2 u_size;
out vec4 o;

uvec4 pixel(ivec2 p) {
    return uvec4(floor(texelFetch(u_src, p, 0) * 255.0 + 0.5));
}

uvec3 straight(uvec4 c) {
    if (c.a == 0u) return uvec3(0u);
    return min((c.rgb * 255u + c.a / 2u) / c.a, uvec3(255u));
}

bool matchesThreshold(uvec4 c) {
    uvec3 rgb = straight(c);
    uint v = ((c.a << 24u) | (rgb.r << 16u) | (rgb.g << 8u) | rgb.b) & u_mask;
    uint t = u_threshold & u_mask;
    if (u_op == 0) return v < t;
    if (u_op == 1) return v <= t;
    if (u_op == 2) return v > t;
    if (u_op == 3) return v >= t;
    if (u_op == 4) return v == t;
    return v != t;
}

void main() {
    ivec2 p = ivec2(gl_FragCoord.xy);
    if (u_pass == 0) {
        uvec4 c = pixel(p + u_offset);
        if (matchesThreshold(c)) o = u_color;
        else if (!u_copy) discard;
        else if (u_opaque) o = vec4(vec3(straight(c)) / 255.0, 1.0);
        else o = vec4(c) / 255.0;
        return;
    }
    uint count = 0u;
    for (int y = 0; y < 4; ++y) {
        for (int x = 0; x < 4; ++x) {
            ivec2 q = p * 4 + ivec2(x, y);
            if (any(greaterThanEqual(q, u_size))) continue;
            uvec4 c = pixel(q + u_offset);
            if (u_pass == 1) {
                if (matchesThreshold(c)) ++count;
            } else {
                count += c.r | (c.g << 8u) | (c.b << 16u) | (c.a << 24u);
            }
        }
    }
    o = vec4(uvec4(count, count >> 8u, count >> 16u, count >> 24u) & uvec4(255u)) / 255.0;
}
