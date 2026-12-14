//! Filters, as passes between render targets at device resolution. Sizes
//! and distances arrive in device pixels (the core scales them).

use flint_swf::{Filter, Rgba};
use glow::HasContext;

use crate::cache::Target;
use crate::{GlBackend, Prog};

/// Binds `out` and draws one full-target quad with `prog` after `setup`.
fn pass(b: &GlBackend, prog: &Prog, out: &Target, setup: impl FnOnce(&glow::Context, &Prog)) {
    let gl = &b.gl;
    unsafe {
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(out.fbo));
        gl.viewport(0, 0, out.w as i32, out.h as i32);
        gl.disable(glow::BLEND);
        gl.disable(glow::STENCIL_TEST);
        gl.color_mask(true, true, true, true);
        gl.use_program(Some(prog.program));
        gl.uniform_4_f32(prog.loc("u_rect"), 0.0, 0.0, out.w as f32, out.h as f32);
        gl.uniform_2_f32(prog.loc("u_target"), out.w as f32, out.h as f32);
        gl.uniform_4_f32(prog.loc("u_srcrect"), 0.0, 0.0, 1.0, 1.0);
        setup(gl, prog);
        gl.bind_vertex_array(Some(b.quad_vao));
        gl.draw_arrays(glow::TRIANGLES, 0, 6);
        gl.bind_vertex_array(None);
    }
}

fn bind_tex(b: &GlBackend, unit: u32, tex: glow::Texture, linear: bool) {
    unsafe {
        b.gl.active_texture(glow::TEXTURE0 + unit);
        b.gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        b.gl.bind_sampler(unit, Some(b.samplers[linear as usize]));
        b.gl.active_texture(glow::TEXTURE0);
    }
}

/// A box blur of `src`, `passes` times in each direction. `None` when the
/// blur is a no-op.
fn blur(b: &mut GlBackend, src: glow::Texture, w: u32, h: u32, bx: f32, by: f32, passes: u8) -> Option<Target> {
    let (bx, by) = (bx.min(255.0), by.min(255.0));
    if passes == 0 || (bx <= 1.0 && by <= 1.0) {
        return None;
    }
    let mut cur: Option<Target> = None;
    for _ in 0..passes {
        for (size, step) in [(bx, (1.0 / w as f32, 0.0)), (by, (0.0, 1.0 / h as f32))] {
            if size <= 1.0 {
                continue;
            }
            let out = b.pool.get(&b.gl, w, h, 0, false);
            let input = cur.as_ref().map(|t| t.tex).unwrap_or(src);
            bind_tex(b, 0, input, false);
            pass(b, &b.p.blur, &out, |gl, p| unsafe {
                gl.uniform_2_f32(p.loc("u_step"), step.0, step.1);
                gl.uniform_1_f32(p.loc("u_size"), size);
            });
            if let Some(old) = cur.replace(out) {
                b.pool.put(old);
            }
        }
    }
    cur
}

fn premul(c: &Rgba) -> [f32; 4] {
    let a = c.a as f32 / 255.0;
    [c.r as f32 / 255.0 * a, c.g as f32 / 255.0 * a, c.b as f32 / 255.0 * a, a]
}

fn straight(c: &Rgba) -> [f32; 4] {
    [c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0, c.a as f32 / 255.0]
}

/// Device offset to uv (v grows upward in textures).
fn uv_offset(angle: f32, distance: f32, w: u32, h: u32) -> (f32, f32) {
    (angle.cos() * distance / w as f32, -(angle.sin() * distance) / h as f32)
}

/// Filters implemented by `apply` below.
pub const SUPPORTED_FILTERS: &[&str] = &[
    "Blur",
    "ColorMatrix",
    "Convolution",
    "DropShadow",
    "Glow",
    "GradientGlow",
    "Bevel",
    "GradientBevel",
];

/// Applies one filter to `src` (resolved); returns the result, giving
/// `src` back to the pool if it is not the result.
pub(crate) fn apply(b: &mut GlBackend, src: Target, f: &Filter) -> Target {
    let (w, h) = (src.w, src.h);
    match f {
        Filter::Blur { blur_x, blur_y, passes } => match blur(b, src.tex, w, h, *blur_x, *blur_y, *passes) {
            Some(t) => {
                b.pool.put(src);
                t
            }
            None => src,
        },
        Filter::ColorMatrix { matrix } => {
            let m = matrix;
            let cols = [
                m[0], m[5], m[10], m[15], m[1], m[6], m[11], m[16], m[2], m[7], m[12], m[17], m[3], m[8], m[13], m[18],
            ];
            let off = [m[4] / 255.0, m[9] / 255.0, m[14] / 255.0, m[19] / 255.0];
            let out = b.pool.get(&b.gl, w, h, 0, false);
            bind_tex(b, 0, src.tex, false);
            pass(b, &b.p.cmatrix, &out, |gl, p| unsafe {
                gl.uniform_matrix_4_f32_slice(p.loc("u_m"), false, &cols);
                gl.uniform_4_f32_slice(p.loc("u_off"), &off);
            });
            b.pool.put(src);
            out
        }
        Filter::Convolution { matrix_x, matrix_y, divisor, bias, matrix, default_color, clamp, preserve_alpha } => {
            if *matrix_x == 0 || *matrix_y == 0 || *matrix_x > 7 || *matrix_y > 7 {
                return src;
            }
            let mut k = [0f32; 49];
            for (i, v) in matrix.iter().take(49).enumerate() {
                k[i] = *v;
            }
            let div = if *divisor == 0.0 { 1.0 } else { *divisor };
            let out = b.pool.get(&b.gl, w, h, 0, false);
            bind_tex(b, 0, src.tex, false);
            pass(b, &b.p.convolve, &out, |gl, p| unsafe {
                gl.uniform_2_f32(p.loc("u_texel"), 1.0 / w as f32, 1.0 / h as f32);
                gl.uniform_2_i32(p.loc("u_size"), *matrix_x as i32, *matrix_y as i32);
                gl.uniform_1_f32_slice(p.loc("u_k"), &k);
                gl.uniform_1_f32(p.loc("u_divisor"), div);
                gl.uniform_1_f32(p.loc("u_bias"), *bias);
                gl.uniform_1_i32(p.loc("u_clamp"), *clamp as i32);
                gl.uniform_1_i32(p.loc("u_keep_alpha"), *preserve_alpha as i32);
                gl.uniform_4_f32_slice(p.loc("u_default"), &straight(default_color));
            });
            b.pool.put(src);
            out
        }
        Filter::DropShadow { color, blur_x, blur_y, angle, distance, strength, inner, knockout, composite_source, passes } => {
            shadow(b, src, ShadowArgs {
                color: Some(*color),
                stops: None,
                blur: (*blur_x, *blur_y, *passes),
                offset: uv_offset(*angle, *distance, w, h),
                strength: *strength,
                inner: *inner,
                knockout: *knockout,
                composite: *composite_source,
            })
        }
        Filter::Glow { color, blur_x, blur_y, strength, inner, knockout, composite_source, passes } => shadow(b, src, ShadowArgs {
            color: Some(*color),
            stops: None,
            blur: (*blur_x, *blur_y, *passes),
            offset: (0.0, 0.0),
            strength: *strength,
            inner: *inner,
            knockout: *knockout,
            composite: *composite_source,
        }),
        Filter::GradientGlow { stops, blur_x, blur_y, angle, distance, strength, inner, knockout, composite_source, passes, .. } => {
            shadow(b, src, ShadowArgs {
                color: None,
                stops: Some(stops),
                blur: (*blur_x, *blur_y, *passes),
                offset: uv_offset(*angle, *distance, w, h),
                strength: *strength,
                inner: *inner,
                knockout: *knockout,
                composite: *composite_source,
            })
        }
        Filter::Bevel { shadow: sh, highlight, blur_x, blur_y, angle, distance, strength, inner, knockout, on_top, passes, .. } => {
            bevel(b, src, BevelArgs {
                colors: Some((premul(highlight), premul(sh))),
                stops: None,
                blur: (*blur_x, *blur_y, *passes),
                offset: uv_offset(*angle, *distance, w, h),
                strength: *strength,
                kind: if *on_top { 2 } else if *inner { 1 } else { 0 },
                knockout: *knockout,
            })
        }
        Filter::GradientBevel { stops, blur_x, blur_y, angle, distance, strength, inner, knockout, on_top, passes, .. } => {
            bevel(b, src, BevelArgs {
                colors: None,
                stops: Some(stops),
                blur: (*blur_x, *blur_y, *passes),
                offset: uv_offset(*angle, *distance, w, h),
                strength: *strength,
                kind: if *on_top { 2 } else if *inner { 1 } else { 0 },
                knockout: *knockout,
            })
        }
    }
}

struct ShadowArgs<'a> {
    color: Option<Rgba>,
    stops: Option<&'a [(u8, Rgba)]>,
    blur: (f32, f32, u8),
    offset: (f32, f32),
    strength: f32,
    inner: bool,
    knockout: bool,
    composite: bool,
}

fn ramp_for(b: &mut GlBackend, stops: &[(u8, Rgba)]) -> glow::Texture {
    let s: Vec<(u8, [u8; 4])> = stops.iter().map(|(r, c)| (*r, [c.r, c.g, c.b, c.a])).collect();
    b.ramps.get(&b.gl, 0, &s)
}

fn shadow(b: &mut GlBackend, src: Target, a: ShadowArgs) -> Target {
    let (w, h) = (src.w, src.h);
    let blurred = blur(b, src.tex, w, h, a.blur.0, a.blur.1, a.blur.2);
    let blur_tex = blurred.as_ref().map(|t| t.tex).unwrap_or(src.tex);
    let ramp = a.stops.map(|s| ramp_for(b, s));
    let out = b.pool.get(&b.gl, w, h, 0, false);
    bind_tex(b, 0, src.tex, false);
    bind_tex(b, 1, blur_tex, true);
    if let Some(r) = ramp {
        bind_tex(b, 2, r, true);
    }
    let color = a.color.map(|c| straight(&c)).unwrap_or([0.0; 4]);
    pass(b, &b.p.shadow, &out, |gl, p| unsafe {
        gl.uniform_1_i32(p.loc("u_ramp_on"), ramp.is_some() as i32);
        gl.uniform_4_f32_slice(p.loc("u_color"), &color);
        gl.uniform_2_f32(p.loc("u_offset"), a.offset.0, a.offset.1);
        gl.uniform_1_f32(p.loc("u_strength"), a.strength);
        gl.uniform_1_i32(p.loc("u_inner"), a.inner as i32);
        gl.uniform_1_i32(p.loc("u_knockout"), a.knockout as i32);
        gl.uniform_1_i32(p.loc("u_composite"), a.composite as i32);
    });
    if let Some(t) = blurred {
        b.pool.put(t);
    }
    b.pool.put(src);
    out
}

struct BevelArgs<'a> {
    colors: Option<([f32; 4], [f32; 4])>,
    stops: Option<&'a [(u8, Rgba)]>,
    blur: (f32, f32, u8),
    offset: (f32, f32),
    strength: f32,
    kind: i32,
    knockout: bool,
}

fn bevel(b: &mut GlBackend, src: Target, a: BevelArgs) -> Target {
    let (w, h) = (src.w, src.h);
    let blurred = blur(b, src.tex, w, h, a.blur.0, a.blur.1, a.blur.2);
    let blur_tex = blurred.as_ref().map(|t| t.tex).unwrap_or(src.tex);
    let ramp = a.stops.map(|s| ramp_for(b, s));
    let out = b.pool.get(&b.gl, w, h, 0, false);
    bind_tex(b, 0, src.tex, false);
    bind_tex(b, 1, blur_tex, true);
    if let Some(r) = ramp {
        bind_tex(b, 2, r, true);
    }
    let (hi, sh) = a.colors.unwrap_or(([0.0; 4], [0.0; 4]));
    pass(b, &b.p.bevel, &out, |gl, p| unsafe {
        gl.uniform_1_i32(p.loc("u_ramp_on"), ramp.is_some() as i32);
        gl.uniform_4_f32_slice(p.loc("u_highlight"), &hi);
        gl.uniform_4_f32_slice(p.loc("u_shadow"), &sh);
        gl.uniform_2_f32(p.loc("u_offset"), a.offset.0, a.offset.1);
        gl.uniform_1_f32(p.loc("u_strength"), a.strength);
        gl.uniform_1_i32(p.loc("u_type"), a.kind);
        gl.uniform_1_i32(p.loc("u_knockout"), a.knockout as i32);
    });
    if let Some(t) = blurred {
        b.pool.put(t);
    }
    b.pool.put(src);
    out
}
