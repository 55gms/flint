//! GPU resources that live across frames: render targets (pooled by size),
//! gradient ramps, and cached layers (cacheAsBitmap and filtered subtrees).

use std::collections::HashMap;

use flint_core::display::NodeId;
use flint_swf::Gradient;
use glow::HasContext;

/// A colour texture with a framebuffer, and optionally a multisampled
/// framebuffer to draw into (resolved into the texture) and a stencil.
pub struct Target {
    pub w: u32,
    pub h: u32,
    pub samples: i32,
    pub stencil: bool,
    pub fbo: glow::Framebuffer,
    pub tex: glow::Texture,
    pub msaa: Option<(glow::Framebuffer, glow::Renderbuffer, glow::Renderbuffer)>,
    pub ds: Option<glow::Renderbuffer>,
    pub last_used: u64,
}

impl Target {
    /// The framebuffer draws go to.
    pub fn draw_fbo(&self) -> glow::Framebuffer {
        self.msaa.as_ref().map(|m| m.0).unwrap_or(self.fbo)
    }

    pub fn new(gl: &glow::Context, w: u32, h: u32, samples: i32, stencil: bool) -> Target {
        unsafe {
            let tex = gl.create_texture().expect("texture");
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                w as i32,
                h as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
            let fbo = gl.create_framebuffer().expect("framebuffer");
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(tex), 0);
            let mut ds = None;
            let mut msaa = None;
            if samples > 0 {
                let mfbo = gl.create_framebuffer().expect("framebuffer");
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(mfbo));
                let color = gl.create_renderbuffer().expect("renderbuffer");
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(color));
                gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, samples, glow::RGBA8, w as i32, h as i32);
                gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(color));
                let st = gl.create_renderbuffer().expect("renderbuffer");
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(st));
                gl.renderbuffer_storage_multisample(
                    glow::RENDERBUFFER,
                    samples,
                    glow::DEPTH24_STENCIL8,
                    w as i32,
                    h as i32,
                );
                gl.framebuffer_renderbuffer(
                    glow::FRAMEBUFFER,
                    glow::DEPTH_STENCIL_ATTACHMENT,
                    glow::RENDERBUFFER,
                    Some(st),
                );
                msaa = Some((mfbo, color, st));
            } else if stencil {
                let st = gl.create_renderbuffer().expect("renderbuffer");
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(st));
                gl.renderbuffer_storage(glow::RENDERBUFFER, glow::DEPTH24_STENCIL8, w as i32, h as i32);
                gl.framebuffer_renderbuffer(
                    glow::FRAMEBUFFER,
                    glow::DEPTH_STENCIL_ATTACHMENT,
                    glow::RENDERBUFFER,
                    Some(st),
                );
                ds = Some(st);
            }
            Target { w, h, samples, stencil, fbo, tex, msaa, ds, last_used: 0 }
        }
    }

    /// Copies the multisampled colour into the texture.
    pub fn resolve(&self, gl: &glow::Context) {
        if let Some((m, _, _)) = self.msaa {
            unsafe {
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(m));
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.fbo));
                let (w, h) = (self.w as i32, self.h as i32);
                gl.blit_framebuffer(0, 0, w, h, 0, 0, w, h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            }
        }
    }

    pub fn delete(self, gl: &glow::Context) {
        unsafe {
            gl.delete_framebuffer(self.fbo);
            gl.delete_texture(self.tex);
            if let Some((f, c, s)) = self.msaa {
                gl.delete_framebuffer(f);
                gl.delete_renderbuffer(c);
                gl.delete_renderbuffer(s);
            }
            if let Some(s) = self.ds {
                gl.delete_renderbuffer(s);
            }
        }
    }
}

/// Targets kept for reuse, by size and kind.
#[derive(Default)]
pub struct Pool {
    free: HashMap<(u32, u32, i32, bool), Vec<Target>>,
    pub frame: u64,
}

/// Frames an unused pooled target or cached layer is kept.
const KEEP_FRAMES: u64 = 120;

impl Pool {
    pub fn get(&mut self, gl: &glow::Context, w: u32, h: u32, samples: i32, stencil: bool) -> Target {
        let mut t = self
            .free
            .get_mut(&(w, h, samples, stencil))
            .and_then(|v| v.pop())
            .unwrap_or_else(|| Target::new(gl, w, h, samples, stencil));
        t.last_used = self.frame;
        t
    }

    pub fn put(&mut self, t: Target) {
        self.free.entry((t.w, t.h, t.samples, t.stencil)).or_default().push(t);
    }

    /// Deletes targets unused for a while.
    pub fn trim(&mut self, gl: &glow::Context) {
        let frame = self.frame;
        for v in self.free.values_mut() {
            let (keep, drop): (Vec<Target>, Vec<Target>) =
                std::mem::take(v).into_iter().partition(|t| frame.saturating_sub(t.last_used) < KEEP_FRAMES);
            *v = keep;
            for t in drop {
                t.delete(gl);
            }
        }
        self.free.retain(|_, v| !v.is_empty());
    }
}

/// 256x1 ramps of straight RGBA, one per distinct gradient.
#[derive(Default)]
pub struct Ramps {
    map: HashMap<(u8, Vec<(u8, [u8; 4])>), glow::Texture>,
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// The ramp's 256 colours: stops interpolated in sRGB, or in linear RGB when
/// `interpolation` is 1.
pub fn ramp_pixels(interpolation: u8, stops: &[(u8, [u8; 4])]) -> Vec<u8> {
    let mut out = vec![0u8; 256 * 4];
    if stops.is_empty() {
        return out;
    }
    let linear = interpolation == 1;
    for i in 0..256usize {
        let t = i as u8;
        let mut c = stops[0].1;
        // Of several stops at one position the first is reached: those
        // piled up at 255 behind it are never seen.
        if t > stops[stops.len() - 1].0 {
            c = stops[stops.len() - 1].1;
        } else if t > stops[0].0 {
            for w in stops.windows(2) {
                let (r0, c0) = w[0];
                let (r1, c1) = w[1];
                if t >= r0 && t <= r1 {
                    let f = if r1 > r0 { (t - r0) as f32 / (r1 - r0) as f32 } else { 0.0 };
                    for k in 0..4 {
                        let (a, b) = (c0[k] as f32 / 255.0, c1[k] as f32 / 255.0);
                        let v = if linear && k < 3 {
                            linear_to_srgb(srgb_to_linear(a) + (srgb_to_linear(b) - srgb_to_linear(a)) * f)
                        } else {
                            a + (b - a) * f
                        };
                        c[k] = (v * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                    break;
                }
            }
        }
        out[i * 4..i * 4 + 4].copy_from_slice(&c);
    }
    out
}

impl Ramps {
    pub fn get(&mut self, gl: &glow::Context, interpolation: u8, stops: &[(u8, [u8; 4])]) -> glow::Texture {
        let key = (interpolation, stops.to_vec());
        if let Some(t) = self.map.get(&key) {
            return *t;
        }
        let px = ramp_pixels(interpolation, stops);
        let tex = unsafe {
            let tex = gl.create_texture().expect("texture");
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                256,
                1,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&px)),
            );
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
            tex
        };
        self.map.insert(key, tex);
        tex
    }

    /// A ramp made earlier (shapes make theirs when registered).
    pub fn lookup(&self, g: &Gradient) -> Option<glow::Texture> {
        let stops: Vec<(u8, [u8; 4])> = g.records.iter().map(|(r, c)| (*r, [c.r, c.g, c.b, c.a])).collect();
        self.map.get(&(g.interpolation, stops)).copied()
    }

    pub fn for_gradient(&mut self, gl: &glow::Context, g: &Gradient) -> glow::Texture {
        let stops: Vec<(u8, [u8; 4])> = g.records.iter().map(|(r, c)| (*r, [c.r, c.g, c.b, c.a])).collect();
        self.get(gl, g.interpolation, &stops)
    }
}

/// A finished (filtered) layer kept for reuse.
pub struct CachedLayer {
    pub target: Target,
    /// Device-pixel size it covers.
    pub w: u32,
    pub h: u32,
}

#[derive(Default)]
pub struct LayerCache {
    pub map: HashMap<NodeId, CachedLayer>,
}

impl LayerCache {
    pub fn drop_key(&mut self, pool: &mut Pool, key: NodeId) {
        if let Some(c) = self.map.remove(&key) {
            pool.put(c.target);
        }
    }

    /// Returns layers unused for a while to the pool.
    pub fn trim(&mut self, pool: &mut Pool) {
        let frame = pool.frame;
        let stale: Vec<NodeId> = self
            .map
            .iter()
            .filter(|(_, c)| frame.saturating_sub(c.target.last_used) > 2)
            .map(|(k, _)| *k)
            .collect();
        for k in stale {
            self.drop_key(pool, k);
        }
    }
}
