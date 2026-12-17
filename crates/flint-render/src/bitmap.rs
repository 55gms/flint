//! BitmapData surfaces use the same row order as uploaded images. Row zero
//! is GL's bottom row here, unlike a stage or an offscreen display list.

use super::{GlBackend, blend};
use flint_core::bitmap::Rgba8Image;
use flint_core::render::{BitmapHandle, BitmapOp, ColorTransform, Matrix, Threshold};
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
                self.reset_state();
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
        unsafe {
            let gl = &self.gl;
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
                self.reset_state();
                self.texture_quad(tex, m, &color, smooth, (w, h));
                self.gl.bind_vertex_array(None);
                self.reset_state();
            } else if let BitmapOp::Fill(c) = op {
                let [r, g, b, a] = c.map(|v| v as f32 / 255.);
                gl.clear_color(r, g, b, a);
                gl.clear(glow::COLOR_BUFFER_BIT);
            }
            self.gl.disable(glow::SCISSOR_TEST);
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        }
        if let Some(t) = scratch {
            self.pool.put(t);
        }
        Some(())
    }

    pub(super) fn threshold(&mut self, dest: BitmapHandle, op: Threshold) -> Option<u32> {
        let (fbo, dw, dh) = self.bitmap_fbo(dest)?;
        let (src_tex, sw, sh) = {
            let s = self.bitmaps.get(op.source.0 as usize)?.as_ref()?;
            (s.tex, s.w, s.h)
        };
        if sw == 0 || sh == 0 || sw > self.max_texture || sh > self.max_texture {
            return None;
        }
        let [x0, y0, x1, y1] = op.rect;
        if x0 >= x1 || y0 >= y1 {
            return Some(0);
        }
        let (rw, rh) = ((x1 - x0) as u32, (y1 - y0) as u32);
        let (dx0, dy0) = (x0 + op.offset.0, y0 + op.offset.1);
        let dy1 = dy0 + rh as i32;
        if x0 < 0 || y0 < 0 || x1 > sw as i32 || y1 > sh as i32
            || dx0 < 0 || dy0 < 0 || dx0 + rw as i32 > dw as i32 || dy1 > dh as i32
        {
            return None;
        }

        // GL forbids sampling a texture attached to the draw framebuffer.
        let mut scratch = None;
        let (src_tex, src_origin) = if op.source == dest {
            let target = self.pool.get(&self.gl, rw, rh, 0, false);
            unsafe {
                let gl = &self.gl;
                gl.disable(glow::SCISSOR_TEST);
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(fbo));
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(target.fbo));
                gl.blit_framebuffer(x0, y0, x1, y1, 0, 0, rw as i32, rh as i32, glow::COLOR_BUFFER_BIT, glow::NEAREST);
            }
            let tex = target.tex;
            scratch = Some(target);
            (tex, (0, 0))
        } else {
            (src_tex, (x0, y0))
        };

        let gl = &self.gl;
        let prog = self.p.threshold.get_or_insert_with(|| {
            let mut uniforms = super::QUAD_U.to_vec();
            uniforms.extend_from_slice(&[
                "u_pass",
                "u_op",
                "u_threshold",
                "u_mask",
                "u_copy",
                "u_opaque",
                "u_color",
                "u_offset",
                "u_size",
            ]);
            super::compile(
                gl,
                include_str!("shaders/quad.vert"),
                include_str!("shaders/threshold.frag"),
                &uniforms,
                &[("u_src", 0)],
            )
        });
        let color = op.color.map(|v| v as f32 / 255.);

        let count = unsafe {
            gl.disable(glow::BLEND);
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::STENCIL_TEST);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.color_mask(true, true, true, true);
            gl.use_program(Some(prog.program));
            gl.uniform_1_i32(prog.loc("u_op"), op.op as i32);
            gl.uniform_1_u32(prog.loc("u_threshold"), op.threshold);
            gl.uniform_1_u32(prog.loc("u_mask"), op.mask);
            gl.uniform_1_i32(prog.loc("u_copy"), op.copy as i32);
            gl.uniform_1_i32(prog.loc("u_opaque"), op.opaque as i32);
            gl.uniform_4_f32(prog.loc("u_color"), color[0], color[1], color[2], color[3]);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_sampler(0, Some(self.samplers[0]));
            gl.bind_vertex_array(Some(self.quad_vao));

            // Pass 0: write matching (and optionally non-matching) pixels to dest.
            // quad.vert flips Y, so place the quad at dh - dy1 to cover gl_FragCoord.y in [dy0, dy1).
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.viewport(0, 0, dw as i32, dh as i32);
            gl.bind_texture(glow::TEXTURE_2D, Some(src_tex));
            gl.uniform_4_f32(prog.loc("u_rect"), dx0 as f32, (dh as i32 - dy1) as f32, rw as f32, rh as f32);
            gl.uniform_2_f32(prog.loc("u_target"), dw as f32, dh as f32);
            gl.uniform_1_i32(prog.loc("u_pass"), 0);
            gl.uniform_2_i32(prog.loc("u_offset"), src_origin.0 - dx0, src_origin.1 - dy0);
            gl.draw_arrays(glow::TRIANGLES, 0, 6);

            // Pass 1: count matching pixels in 4x4 tiles.
            let mut cur = self.pool.get(gl, rw.div_ceil(4), rh.div_ceil(4), 0, false);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(cur.fbo));
            gl.viewport(0, 0, cur.w as i32, cur.h as i32);
            gl.bind_texture(glow::TEXTURE_2D, Some(src_tex));
            gl.uniform_4_f32(prog.loc("u_rect"), 0., 0., cur.w as f32, cur.h as f32);
            gl.uniform_2_f32(prog.loc("u_target"), cur.w as f32, cur.h as f32);
            gl.uniform_1_i32(prog.loc("u_pass"), 1);
            gl.uniform_2_i32(prog.loc("u_offset"), src_origin.0, src_origin.1);
            gl.uniform_2_i32(prog.loc("u_size"), rw as i32, rh as i32);
            gl.draw_arrays(glow::TRIANGLES, 0, 6);

            // Later passes: reduce 4x4 tiles until one pixel holds the total count.
            gl.uniform_1_i32(prog.loc("u_pass"), 2);
            gl.uniform_2_i32(prog.loc("u_offset"), 0, 0);
            while cur.w > 1 || cur.h > 1 {
                let next = self.pool.get(gl, cur.w.div_ceil(4), cur.h.div_ceil(4), 0, false);
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(next.fbo));
                gl.viewport(0, 0, next.w as i32, next.h as i32);
                gl.bind_texture(glow::TEXTURE_2D, Some(cur.tex));
                gl.uniform_4_f32(prog.loc("u_rect"), 0., 0., next.w as f32, next.h as f32);
                gl.uniform_2_f32(prog.loc("u_target"), next.w as f32, next.h as f32);
                gl.uniform_2_i32(prog.loc("u_size"), cur.w as i32, cur.h as i32);
                gl.draw_arrays(glow::TRIANGLES, 0, 6);
                let old = std::mem::replace(&mut cur, next);
                self.pool.put(old);
            }

            let mut bytes = [0u8; 4];
            gl.read_pixels(0, 0, 1, 1, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut bytes)));
            gl.bind_vertex_array(None);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            self.pool.put(cur);
            u32::from_le_bytes(bytes)
        };

        if let Some(t) = scratch {
            self.pool.put(t);
        }
        self.reset_state();
        Some(count)
    }
}
