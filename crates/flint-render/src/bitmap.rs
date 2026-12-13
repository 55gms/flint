//! BitmapData surfaces use the same row order as uploaded images. Row zero
//! is GL's bottom row here, unlike a stage or an offscreen display list.

use super::{GlBackend, blend};
use flint_core::bitmap::Rgba8Image;
use flint_core::render::{BitmapHandle, BitmapOp, ColorTransform, Matrix};
use flint_swf::BlendMode;
use glow::HasContext;

impl GlBackend {
    fn bitmap_fbo(&mut self, handle: BitmapHandle) -> Option<(glow::Framebuffer, u32, u32)> {
        let t = self.bitmaps.get_mut(handle.0 as usize)?.as_mut()?;
        if t.w == 0 || t.h == 0 || t.w > self.max_texture || t.h > self.max_texture {
            return None;
        }
        let gl = &self.gl;
        let fbo = match t.fbo {
            Some(fbo) => fbo,
            None => unsafe {
                let fbo = gl.create_framebuffer().ok()?;
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
                gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(t.tex), 0);
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                t.fbo = Some(fbo);
                fbo
            },
        };
        Some((fbo, t.w, t.h))
    }

    pub(super) fn read_texture(&mut self, handle: BitmapHandle, out: &mut Rgba8Image) -> Option<()> {
        let (fbo, w, h) = self.bitmap_fbo(handle)?;
        if (out.width, out.height) != (w, h) {
            return None;
        }
        unsafe {
            let gl = &self.gl;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.read_pixels(
                0,
                0,
                w as i32,
                h as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut out.premultiplied)),
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        }
        Some(())
    }

    pub(super) fn bitmap_op(&mut self, dest: BitmapHandle, clip: [i32; 4], op: BitmapOp<'_>) -> Option<()> {
        let (fbo, w, h) = self.bitmap_fbo(dest)?;
        let mut scratch = None;
        let quad = match op {
            BitmapOp::Fill(_) => None,
            BitmapOp::Filter {
                source,
                rect,
                dest,
                padding,
                filter,
                opaque,
            } => {
                // Stage filters use bottom-up textures. Copy the requested
                // rectangle with a Y flip and room for the filter's halo.
                let (src, _, _) = self.bitmap_fbo(source)?;
                let [x0, y0, x1, y1] = rect;
                let (px, py) = padding;
                let fw = ((x1 - x0) as u32).checked_add(px.checked_mul(2)?)?;
                let fh = ((y1 - y0) as u32).checked_add(py.checked_mul(2)?)?;
                if fw > self.max_texture || fh > self.max_texture || fw as u64 * fh as u64 > 16_777_215 {
                    return None;
                }
                let target = self.pool.get(&self.gl, fw, fh, 0, false);
                unsafe {
                    let gl = &self.gl;
                    gl.disable(glow::SCISSOR_TEST);
                    gl.color_mask(true, true, true, true);
                    gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(src));
                    gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(target.fbo));
                    gl.clear_color(0., 0., 0., 0.);
                    gl.clear(glow::COLOR_BUFFER_BIT);
                    gl.blit_framebuffer(
                        x0,
                        y0,
                        x1,
                        y1,
                        px as i32,
                        (fh - py) as i32,
                        (fw - px) as i32,
                        py as i32,
                        glow::COLOR_BUFFER_BIT,
                        glow::NEAREST,
                    );
                }
                let out = super::filters::apply(self, target, filter);
                let tex = out.tex;
                scratch = Some(out);
                let mut m = Matrix::scale(fw as f32, fh as f32);
                m.tx = dest.0 as f32 - px as f32;
                m.ty = h as f32 - dest.1 as f32 - (fh - py) as f32;
                let mut color = ColorTransform::IDENTITY;
                if opaque {
                    color.mult[3] = 0.;
                    color.add[3] = 255.;
                }
                Some((tex, m, color, false, None))
            }
            BitmapOp::Draw(list) => {
                let target = self.render_image(list)?;
                let tex = target.tex;
                scratch = Some(target);
                Some((
                    tex,
                    Matrix::scale(w as f32, h as f32),
                    ColorTransform::IDENTITY,
                    false,
                    Some(BlendMode::Normal),
                ))
            }
            BitmapOp::Blit {
                source,
                transform,
                color,
                smooth,
                blend,
            } => {
                if blend.and_then(blend::shader_mode).is_some() {
                    return None;
                }
                let t = self.bitmaps.get(source.0 as usize)?.as_ref()?;
                if t.w > self.max_texture || t.h > self.max_texture {
                    return None;
                }
                // Map the unit quad to source pixels, then invert the Y axis
                // because the fill vertex shader expects stage coordinates.
                let flip = Matrix {
                    d: -1.,
                    ty: h as f32,
                    ..Matrix::IDENTITY
                };
                let m = flip.mul(&transform).mul(&Matrix::scale(t.w as f32, t.h as f32));
                let tex = if source == dest {
                    // GL forbids sampling a texture attached to the draw framebuffer.
                    let target = self.pool.get(&self.gl, w, h, 0, false);
                    let (x, y) = (w as i32, h as i32);
                    unsafe {
                        let gl = &self.gl;
                        gl.disable(glow::SCISSOR_TEST);
                        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(fbo));
                        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(target.fbo));
                        gl.blit_framebuffer(0, 0, x, y, 0, 0, x, y, glow::COLOR_BUFFER_BIT, glow::NEAREST);
                    }
                    let tex = target.tex;
                    scratch = Some(target);
                    tex
                } else {
                    t.tex
                };
                Some((tex, m, color, smooth, blend))
            }
        };
        let gl = &self.gl;
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.viewport(0, 0, w as i32, h as i32);
            gl.color_mask(true, true, true, true);
            gl.disable(glow::STENCIL_TEST);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(clip[0], clip[1], clip[2] - clip[0], clip[3] - clip[1]);
            if let Some((tex, m, color, smooth, mode)) = quad {
                match mode {
                    Some(mode) => blend::apply(gl, mode),
                    None => gl.disable(glow::BLEND),
                }
                self.texture_quad(tex, m, &color, smooth, (w, h));
            } else if let BitmapOp::Fill(c) = op {
                let [r, g, b, a] = c.map(|v| v as f32 / 255.);
                gl.clear_color(r, g, b, a);
                gl.clear(glow::COLOR_BUFFER_BIT);
            }
            gl.disable(glow::SCISSOR_TEST);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        }
        if let Some(t) = scratch {
            self.pool.put(t);
        }
        Some(())
    }
}
