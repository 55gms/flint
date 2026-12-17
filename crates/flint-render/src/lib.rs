//! Flint's renderer: WebGL2 through glow. Shapes are tessellated once per
//! scale bucket and kept on the GPU; masks use the stencil; blend modes and
//! filters draw into offscreen layers.

#[cfg(feature = "avm2")]
mod bitmap;
mod blend;
mod cache;
mod filters;
#[cfg(feature = "avm2")]
mod later;
mod mask;
pub mod tess;


use flint_core::bitmap::Rgba8Image;
use flint_core::geom::{Bounds, ColorTransform, Matrix};
use flint_core::library::ShapeDef;
use flint_core::render::{
    BitmapHandle, BitmapLookup, Command, CommandList, RenderBackend, ShapeHandle, bucket_scale,
};
use flint_core::Quality;
use flint_swf::{BlendMode, Filter};
use glow::HasContext;

use cache::{LayerCache, Pool, Ramps, Target};
use mask::MaskState;
use flint_core::fast::IntMap;
use tess::{Mesh, Paint, ShapeSource, Tessellator, Vertex};

pub use blend::SUPPORTED_BLEND_MODES;
pub use filters::SUPPORTED_FILTERS;
pub use tess::SUPPORTED_FILLS;

struct Prog {
    program: glow::Program,
    /// A handful each: a scan beats hashing the name at every draw.
    u: Vec<(&'static str, glow::UniformLocation)>,
}

impl Prog {
    fn loc(&self, name: &str) -> Option<&glow::UniformLocation> {
        self.u.iter().find(|(n, _)| *n == name).map(|(_, l)| l)
    }
}

fn compile(gl: &glow::Context, vs: &str, fs: &str, uniforms: &[&'static str], samplers: &[(&str, i32)]) -> Prog {
    unsafe {
        let program = gl.create_program().expect("program");
        for (kind, src) in [(glow::VERTEX_SHADER, vs), (glow::FRAGMENT_SHADER, fs)] {
            let s = gl.create_shader(kind).expect("shader");
            gl.shader_source(s, src);
            gl.compile_shader(s);
            if !gl.get_shader_compile_status(s) {
                panic!("shader: {}", gl.get_shader_info_log(s));
            }
            gl.attach_shader(program, s);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            panic!("link: {}", gl.get_program_info_log(program));
        }
        let mut u = Vec::new();
        for name in uniforms {
            if let Some(l) = gl.get_uniform_location(program, name) {
                u.push((*name, l));
            }
        }
        gl.use_program(Some(program));
        for (name, unit) in samplers {
            if let Some(l) = gl.get_uniform_location(program, name) {
                gl.uniform_1_i32(Some(&l), *unit);
            }
        }
        Prog { program, u }
    }
}

struct FillProg {
    program: glow::Program,
    u_matrix: Option<glow::UniformLocation>,
    u_paint: Option<glow::UniformLocation>,
    u_target: Option<glow::UniformLocation>,
    u_kind: Option<glow::UniformLocation>,
    u_spread: Option<glow::UniformLocation>,
    u_focal: Option<glow::UniformLocation>,
    u_mult: Option<glow::UniformLocation>,
    u_add: Option<glow::UniformLocation>,
    u_plain: Option<glow::UniformLocation>,
}

impl FillProg {
    fn from_prog(p: Prog) -> FillProg {
        let take = |name: &str, u: &mut Vec<(&'static str, glow::UniformLocation)>| {
            u.iter().position(|(n, _)| *n == name).map(|i| u.swap_remove(i).1)
        };
        let mut u = p.u;
        FillProg {
            program: p.program,
            u_matrix: take("u_matrix", &mut u),
            u_paint: take("u_paint", &mut u),
            u_target: take("u_target", &mut u),
            u_kind: take("u_kind", &mut u),
            u_spread: take("u_spread", &mut u),
            u_focal: take("u_focal", &mut u),
            u_mult: take("u_mult", &mut u),
            u_add: take("u_add", &mut u),
            u_plain: take("u_plain", &mut u),
        }
    }
}

struct Programs {
    #[cfg(feature = "avm2")]
    threshold: Option<Prog>,
    fill: FillProg,
    composite: Prog,
    blur: Prog,
    cmatrix: Prog,
    convolve: Prog,
    shadow: Prog,
    bevel: Prog,
}

const QUAD_U: &[&str] = &["u_rect", "u_target", "u_srcrect"];

impl Programs {
    fn new(gl: &glow::Context) -> Programs {
        let quad = include_str!("shaders/quad.vert");
        let with = |extra: &[&'static str]| -> Vec<&'static str> { QUAD_U.iter().chain(extra.iter()).copied().collect() };
        Programs {
            #[cfg(feature = "avm2")]
            threshold: None,
            fill: FillProg::from_prog(compile(
                gl,
                include_str!("shaders/fill.vert"),
                include_str!("shaders/fill.frag"),
                &["u_matrix", "u_paint", "u_target", "u_kind", "u_spread", "u_focal", "u_mult", "u_add", "u_plain"],
                &[("u_tex", 0)],
            )),
            composite: compile(gl, quad, include_str!("shaders/composite.frag"), &with(&["u_mode"]), &[("u_src", 0), ("u_dst", 1)]),
            blur: compile(gl, quad, include_str!("shaders/blur.frag"), &with(&["u_step", "u_size"]), &[("u_src", 0)]),
            cmatrix: compile(gl, quad, include_str!("shaders/cmatrix.frag"), &with(&["u_m", "u_off"]), &[("u_src", 0)]),
            convolve: compile(
                gl,
                quad,
                include_str!("shaders/convolve.frag"),
                &with(&["u_texel", "u_size", "u_k", "u_divisor", "u_bias", "u_clamp", "u_keep_alpha", "u_default"]),
                &[("u_src", 0)],
            ),
            shadow: compile(
                gl,
                quad,
                include_str!("shaders/shadow.frag"),
                &with(&["u_ramp_on", "u_color", "u_offset", "u_strength", "u_inner", "u_knockout", "u_composite"]),
                &[("u_src", 0), ("u_blur", 1), ("u_ramp", 2)],
            ),
            bevel: compile(
                gl,
                quad,
                include_str!("shaders/bevel.frag"),
                &with(&["u_ramp_on", "u_highlight", "u_shadow", "u_offset", "u_strength", "u_type", "u_knockout"]),
                &[("u_src", 0), ("u_blur", 1), ("u_ramp", 2)],
            ),
        }
    }
}

enum GpuPaint {
    Solid,
    Gradient { kind: i32, spread: i32, focal: f32, matrix: [f32; 9], tex: glow::Texture },
    Bitmap { handle: BitmapHandle, matrix: [f32; 9], sampler: usize },
}

struct GpuDraw {
    paint: GpuPaint,
    start: i32,
    count: i32,
    stroke: bool,
}

struct GpuMesh {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    ibo: glow::Buffer,
    draws: Vec<GpuDraw>,
}

/// Cached WebGL2 state for the fill shader hot path, skipping redundant
/// WASM->JS GL calls between consecutive draws.
#[derive(Default)]
struct GlState {
    program: Option<glow::Program>,
    vao: Option<glow::VertexArray>,
    tex0: Option<glow::Texture>,
    sampler0: Option<usize>,
    fill_target: (f32, f32),
    fill_plain: Option<bool>,
    fill_kind: Option<i32>,
}

struct ShapeEntry {
    src: ShapeSource,
    meshes: IntMap<u8, GpuMesh>,
}

struct Tex {
    #[cfg(feature = "avm2")]
    fbo: Option<glow::Framebuffer>,
    tex: glow::Texture,
    w: u32,
    h: u32,
}

#[derive(Clone)]
enum LayerKind {
    Main,
    Blend(BlendMode),
    Filter { filters: Vec<Filter>, key: Option<flint_core::display::NodeId> },
}

struct Layer {
    target: Target,
    /// Device pixel of the target's top-left.
    ox: i32,
    oy: i32,
    kind: LayerKind,
    mask: MaskState,
}

pub struct GlBackend {
    gl: glow::Context,
    p: Programs,
    quad_vao: glow::VertexArray,
    shapes: Vec<Option<ShapeEntry>>,
    free_shapes: Vec<u32>,
    bitmaps: Vec<Option<Tex>>,
    ramps: Ramps,
    /// [clamp nearest, clamp linear, repeat nearest, repeat linear].
    samplers: [glow::Sampler; 4],
    pool: Pool,
    layers: LayerCache,
    tess: Tessellator,
    width: u32,
    height: u32,
    quality: Quality,
    max_samples: i32,
    max_texture: u32,
    stack: Vec<Layer>,
    /// > 0 while skipping a layer's commands (empty, or drawn from cache).
    skip: u32,
    state: GlState,
    #[cfg(feature = "avm2")]
    later: later::Later,
}

fn mat3(m: &Matrix) -> [f32; 9] {
    [m.a, m.b, 0.0, m.c, m.d, 0.0, m.tx, m.ty, 1.0]
}

impl GlBackend {
    pub fn new(gl: glow::Context) -> GlBackend {
        unsafe {
            let p = Programs::new(&gl);
            let quad_vao = gl.create_vertex_array().expect("vao");
            gl.bind_vertex_array(Some(quad_vao));
            let vbo = gl.create_buffer().expect("buffer");
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            let unit: [f32; 12] = [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0];
            let bytes: Vec<u8> = unit.iter().flat_map(|f| f.to_le_bytes()).collect();
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 8, 0);
            // The fill shader reads a colour too; quads use opaque white.
            gl.vertex_attrib_4_f32(1, 1.0, 1.0, 1.0, 1.0);
            gl.bind_vertex_array(None);
            let mk = |wrap: u32, filter: u32| {
                let s = gl.create_sampler().expect("sampler");
                gl.sampler_parameter_i32(s, glow::TEXTURE_WRAP_S, wrap as i32);
                gl.sampler_parameter_i32(s, glow::TEXTURE_WRAP_T, wrap as i32);
                gl.sampler_parameter_i32(s, glow::TEXTURE_MIN_FILTER, filter as i32);
                gl.sampler_parameter_i32(s, glow::TEXTURE_MAG_FILTER, filter as i32);
                s
            };
            let samplers = [
                mk(glow::CLAMP_TO_EDGE, glow::NEAREST),
                mk(glow::CLAMP_TO_EDGE, glow::LINEAR),
                mk(glow::REPEAT, glow::NEAREST),
                mk(glow::REPEAT, glow::LINEAR),
            ];
            let max_samples = gl.get_parameter_i32(glow::MAX_SAMPLES).clamp(0, 4);
            let max_texture = gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE).max(2048) as u32;
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            GlBackend {
                gl,
                p,
                quad_vao,
                shapes: Vec::new(),
                free_shapes: Vec::new(),
                bitmaps: Vec::new(),
                ramps: Ramps::default(),
                samplers,
                pool: Pool::default(),
                layers: LayerCache::default(),
                tess: Tessellator::default(),
                width: 1,
                height: 1,
                quality: Quality::High,
                max_samples,
                max_texture,
                stack: Vec::new(),
                skip: 0,
                state: GlState::default(),
                #[cfg(feature = "avm2")]
                later: later::Later::default(),
            }
        }
    }

    pub fn gl(&self) -> &glow::Context {
        &self.gl
    }

    fn samples(&self) -> i32 {
        match self.quality {
            Quality::Low => 0,
            _ => self.max_samples,
        }
    }

    fn top(&self) -> &Layer {
        self.stack.last().expect("layer stack")
    }

    /// Binds the top layer's framebuffer, viewport and stencil state.
    fn bind_top(&self) {
        let l = self.top();
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(l.target.draw_fbo()));
            self.gl.viewport(0, 0, l.target.w as i32, l.target.h as i32);
        }
        l.mask.apply(&self.gl);
    }

    /// Device matrix to the top layer's pixels.
    fn to_layer(&self, m: &Matrix) -> Matrix {
        let l = self.top();
        Matrix::translate(-l.ox as f32, -l.oy as f32).mul(m)
    }

    pub(crate) fn reset_state(&mut self) {
        self.state = GlState::default();
    }

    fn upload(&mut self, mesh: Mesh) -> GpuMesh {
        let mut draws = Vec::with_capacity(mesh.draws.len());
        for d in mesh.draws {
            let paint = match d.paint {
                Paint::Solid => GpuPaint::Solid,
                Paint::Gradient { kind, matrix, gradient } => {
                    let tex = self.ramps.for_gradient(&self.gl, &gradient);
                    GpuPaint::Gradient {
                        kind: kind as i32,
                        spread: gradient.spread.min(2) as i32,
                        focal: gradient.focal.unwrap_or(0.0).clamp(-0.98, 0.98),
                        matrix: mat3(&matrix),
                        tex,
                    }
                }
                Paint::Bitmap { handle, matrix, repeating, smoothed } => GpuPaint::Bitmap {
                    handle,
                    matrix: mat3(&matrix),
                    sampler: (repeating as usize) * 2 + (smoothed as usize),
                },
            };
            draws.push(GpuDraw { paint, start: (d.start * 4) as i32, count: d.count as i32, stroke: d.stroke });
        }
        let gl = &self.gl;
        unsafe {
            let vao = gl.create_vertex_array().expect("vao");
            gl.bind_vertex_array(Some(vao));
            let vbo = gl.create_buffer().expect("buffer");
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            #[cfg(target_endian = "little")]
            {
                const { assert!(std::mem::size_of::<Vertex>() == 12) };
                let bytes = std::slice::from_raw_parts(mesh.vertices.as_ptr() as *const u8, mesh.vertices.len() * 12);
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STATIC_DRAW);
            }
            #[cfg(not(target_endian = "little"))]
            {
                let mut bytes = Vec::with_capacity(mesh.vertices.len() * 12);
                for v in &mesh.vertices {
                    bytes.extend_from_slice(&v.x.to_le_bytes());
                    bytes.extend_from_slice(&v.y.to_le_bytes());
                    bytes.extend_from_slice(&v.color);
                }
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STATIC_DRAW);
            }
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, std::mem::size_of::<Vertex>() as i32, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 4, glow::UNSIGNED_BYTE, true, std::mem::size_of::<Vertex>() as i32, 8);
            let ibo = gl.create_buffer().expect("buffer");
            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ibo));
            #[cfg(target_endian = "little")]
            {
                let ib = std::slice::from_raw_parts(mesh.indices.as_ptr() as *const u8, mesh.indices.len() * 4);
                gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, ib, glow::STATIC_DRAW);
            }
            #[cfg(not(target_endian = "little"))]
            {
                let ib: Vec<u8> = mesh.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
                gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, &ib, glow::STATIC_DRAW);
            }
            gl.bind_vertex_array(None);
            self.state.vao = None;
            self.state.tex0 = None;
            GpuMesh { vao, vbo, ibo, draws }
        }
    }

    fn draw_shape(&mut self, handle: ShapeHandle, bucket: u8, transform: &Matrix, cx: &ColorTransform) {
        let Some(Some(entry)) = self.shapes.get(handle.0 as usize) else {
            return;
        };
        if !entry.meshes.contains_key(&bucket) {
            let mesh = self.tess.tessellate(&entry.src, bucket_scale(bucket));
            let gpu = self.upload(mesh);
            if let Some(Some(e)) = self.shapes.get_mut(handle.0 as usize) {
                e.meshes.insert(bucket, gpu);
            }
        }
        let stencil_only = self.top().mask.stencil_only();
        let m = mat3(&self.to_layer(transform));
        let (tw, th) = (self.top().target.w as f32, self.top().target.h as f32);
        let Some(Some(entry)) = self.shapes.get(handle.0 as usize) else {
            return;
        };
        let Some(mesh) = entry.meshes.get(&bucket) else {
            return;
        };
        let gl = &self.gl;
        let p = &self.p.fill;
        let plain = cx.is_identity();
        unsafe {
            if self.state.program != Some(p.program) {
                gl.use_program(Some(p.program));
                self.state.program = Some(p.program);
            }
            gl.uniform_matrix_3_f32_slice(p.u_matrix.as_ref(), false, &m);
            if self.state.fill_target != (tw, th) {
                gl.uniform_2_f32(p.u_target.as_ref(), tw, th);
                self.state.fill_target = (tw, th);
            }
            if self.state.fill_plain != Some(plain) {
                gl.uniform_1_i32(p.u_plain.as_ref(), plain as i32);
                self.state.fill_plain = Some(plain);
            }
            if !plain {
                let add = [cx.add[0] / 255.0, cx.add[1] / 255.0, cx.add[2] / 255.0, cx.add[3] / 255.0];
                gl.uniform_4_f32_slice(p.u_mult.as_ref(), &cx.mult);
                gl.uniform_4_f32_slice(p.u_add.as_ref(), &add);
            }
            if self.state.vao != Some(mesh.vao) {
                gl.bind_vertex_array(Some(mesh.vao));
                self.state.vao = Some(mesh.vao);
            }
            for d in &mesh.draws {
                if stencil_only && d.stroke {
                    continue;
                }
                match &d.paint {
                    GpuPaint::Solid => {
                        if self.state.fill_kind != Some(0) {
                            gl.uniform_1_i32(p.u_kind.as_ref(), 0);
                            self.state.fill_kind = Some(0);
                        }
                    }
                    GpuPaint::Gradient { kind, spread, focal, matrix, tex } => {
                        if self.state.fill_kind != Some(*kind) {
                            gl.uniform_1_i32(p.u_kind.as_ref(), *kind);
                            self.state.fill_kind = Some(*kind);
                        }
                        gl.uniform_1_i32(p.u_spread.as_ref(), *spread);
                        gl.uniform_1_f32(p.u_focal.as_ref(), *focal);
                        gl.uniform_matrix_3_f32_slice(p.u_paint.as_ref(), false, matrix);
                        if self.state.tex0 != Some(*tex) {
                            gl.active_texture(glow::TEXTURE0);
                            gl.bind_texture(glow::TEXTURE_2D, Some(*tex));
                            self.state.tex0 = Some(*tex);
                        }
                        if self.state.sampler0 != Some(1) {
                            gl.bind_sampler(0, Some(self.samplers[1]));
                            self.state.sampler0 = Some(1);
                        }
                    }
                    GpuPaint::Bitmap { handle, matrix, sampler } => {
                        let Some(Some(t)) = self.bitmaps.get(handle.0 as usize) else {
                            continue;
                        };
                        if self.state.fill_kind != Some(4) {
                            gl.uniform_1_i32(p.u_kind.as_ref(), 4);
                            self.state.fill_kind = Some(4);
                        }
                        gl.uniform_matrix_3_f32_slice(p.u_paint.as_ref(), false, matrix);
                        if self.state.tex0 != Some(t.tex) {
                            gl.active_texture(glow::TEXTURE0);
                            gl.bind_texture(glow::TEXTURE_2D, Some(t.tex));
                            self.state.tex0 = Some(t.tex);
                        }
                        if self.state.sampler0 != Some(*sampler) {
                            gl.bind_sampler(0, Some(self.samplers[*sampler]));
                            self.state.sampler0 = Some(*sampler);
                        }
                    }
                }
                gl.draw_elements(glow::TRIANGLES, d.count, glow::UNSIGNED_INT, d.start);
            }
        }
    }

    fn draw_bitmap(&mut self, handle: BitmapHandle, transform: &Matrix, cx: &ColorTransform, smoothed: bool) {
        let Some(Some(t)) = self.bitmaps.get(handle.0 as usize) else {
            return;
        };
        let (tex, w, h) = (t.tex, t.w, t.h);
        let m = self.to_layer(transform).mul(&Matrix::scale(w as f32 * 20.0, h as f32 * 20.0));
        let size = {
            let target = &self.top().target;
            (target.w, target.h)
        };
        self.texture_quad(tex, m, cx, smoothed, size);
    }

    fn texture_quad(&mut self, tex: glow::Texture, m: Matrix, cx: &ColorTransform, smoothed: bool, size: (u32, u32)) {
        let (tw, th) = (size.0 as f32, size.1 as f32);
        let gl = &self.gl;
        let p = &self.p.fill;
        let plain = cx.is_identity();
        let sampler = smoothed as usize;
        unsafe {
            if self.state.program != Some(p.program) {
                gl.use_program(Some(p.program));
                self.state.program = Some(p.program);
            }
            gl.uniform_matrix_3_f32_slice(p.u_matrix.as_ref(), false, &mat3(&m));
            gl.uniform_matrix_3_f32_slice(p.u_paint.as_ref(), false, &mat3(&Matrix::IDENTITY));
            if self.state.fill_target != (tw, th) {
                gl.uniform_2_f32(p.u_target.as_ref(), tw, th);
                self.state.fill_target = (tw, th);
            }
            if self.state.fill_kind != Some(4) {
                gl.uniform_1_i32(p.u_kind.as_ref(), 4);
                self.state.fill_kind = Some(4);
            }
            if self.state.fill_plain != Some(plain) {
                gl.uniform_1_i32(p.u_plain.as_ref(), plain as i32);
                self.state.fill_plain = Some(plain);
            }
            if !plain {
                let add = [cx.add[0] / 255.0, cx.add[1] / 255.0, cx.add[2] / 255.0, cx.add[3] / 255.0];
                gl.uniform_4_f32_slice(p.u_mult.as_ref(), &cx.mult);
                gl.uniform_4_f32_slice(p.u_add.as_ref(), &add);
            }
            if self.state.tex0 != Some(tex) {
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                self.state.tex0 = Some(tex);
            }
            if self.state.sampler0 != Some(sampler) {
                gl.bind_sampler(0, Some(self.samplers[sampler]));
                self.state.sampler0 = Some(sampler);
            }
            if self.state.vao != Some(self.quad_vao) {
                gl.bind_vertex_array(Some(self.quad_vao));
                self.state.vao = Some(self.quad_vao);
            }
            gl.draw_arrays(glow::TRIANGLES, 0, 6);
        }
    }

    /// Draws `tex` (premultiplied, `w`x`h`) at device rect (x, y) onto the top
    /// layer with the current blend state, using composite `mode` (0 copy).
    fn composite(&mut self, tex: glow::Texture, dst: Option<glow::Texture>, x: i32, y: i32, w: u32, h: u32, mode: i32) {
        let (ox, oy, tw, th) = {
            let l = self.top();
            (l.ox, l.oy, l.target.w as f32, l.target.h as f32)
        };
        let gl = &self.gl;
        let p = &self.p.composite;
        unsafe {
            if self.state.program != Some(p.program) {
                gl.use_program(Some(p.program));
                self.state.program = Some(p.program);
            }
            gl.uniform_4_f32(p.loc("u_rect"), (x - ox) as f32, (y - oy) as f32, w as f32, h as f32);
            gl.uniform_2_f32(p.loc("u_target"), tw, th);
            gl.uniform_4_f32(p.loc("u_srcrect"), 0.0, 0.0, 1.0, 1.0);
            gl.uniform_1_i32(p.loc("u_mode"), mode);
            if self.state.tex0 != Some(tex) {
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                self.state.tex0 = Some(tex);
            }
            if self.state.sampler0 != Some(0) {
                gl.bind_sampler(0, Some(self.samplers[0]));
                self.state.sampler0 = Some(0);
            }
            if let Some(d) = dst {
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(d));
                gl.bind_sampler(1, Some(self.samplers[0]));
                gl.active_texture(glow::TEXTURE0);
            }
            if self.state.vao != Some(self.quad_vao) {
                gl.bind_vertex_array(Some(self.quad_vao));
                self.state.vao = Some(self.quad_vao);
            }
            gl.draw_arrays(glow::TRIANGLES, 0, 6);
        }
    }

    fn push_layer(&mut self, x: i32, y: i32, w: u32, h: u32, kind: LayerKind) {
        let target = self.pool.get(&self.gl, w, h, self.samples(), true);
        self.state.tex0 = None;
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.draw_fbo()));
            self.gl.viewport(0, 0, w as i32, h as i32);
            self.gl.disable(glow::SCISSOR_TEST);
            self.gl.color_mask(true, true, true, true);
            self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
            self.gl.stencil_mask(0xff);
            self.gl.clear_stencil(0);
            self.gl.clear(glow::COLOR_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
        }
        self.stack.push(Layer { target, ox: x, oy: y, kind, mask: MaskState::default() });
        self.bind_top();
        blend::apply(&self.gl, BlendMode::Normal);
    }

    /// Integer device rectangle of `b`, clipped to the canvas and the
    /// texture size limit.
    fn layer_rect(&self, b: &Bounds) -> Option<(i32, i32, u32, u32)> {
        if b.is_empty() || !b.x0.is_finite() || !b.y0.is_finite() {
            return None;
        }
        let x0 = (b.x0.floor() as i64).max(0);
        let y0 = (b.y0.floor() as i64).max(0);
        let x1 = (b.x1.ceil() as i64).min(self.width as i64);
        let y1 = (b.y1.ceil() as i64).min(self.height as i64);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let w = ((x1 - x0) as u32).min(self.max_texture);
        let h = ((y1 - y0) as u32).min(self.max_texture);
        Some((x0 as i32, y0 as i32, w, h))
    }

    fn pop_blend(&mut self) {
        let Some(layer) = self.stack.pop() else {
            return;
        };
        let LayerKind::Blend(mode) = layer.kind else {
            self.stack.push(layer);
            return;
        };
        layer.target.resolve(&self.gl);
        self.bind_top();
        let (x, y, w, h) = (layer.ox, layer.oy, layer.target.w, layer.target.h);
        match blend::shader_mode(mode) {
            None => {
                blend::apply(&self.gl, mode);
                self.composite(layer.target.tex, None, x, y, w, h, 0);
            }
            Some(sm) => {
                // Copy the backdrop under the layer, then combine.
                let back = self.pool.get(&self.gl, w, h, 0, false);
                self.state.tex0 = None;
                let parent = self.top();
                // A multisampled blit must keep its rectangle, so resolve the
                // whole parent first and copy the region from the texture.
                parent.target.resolve(&self.gl);
                unsafe {
                    let gl = &self.gl;
                    gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(parent.target.fbo));
                    gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(back.fbo));
                    let (sx, sy) = (x - parent.ox, parent.target.h as i32 - (y - parent.oy) - h as i32);
                    gl.blit_framebuffer(
                        sx,
                        sy,
                        sx + w as i32,
                        sy + h as i32,
                        0,
                        0,
                        w as i32,
                        h as i32,
                        glow::COLOR_BUFFER_BIT,
                        glow::NEAREST,
                    );
                }
                self.bind_top();
                blend::apply(&self.gl, mode);
                self.composite(layer.target.tex, Some(back.tex), x, y, w, h, sm);
                self.pool.put(back);
            }
        }
        blend::apply(&self.gl, BlendMode::Normal);
        self.pool.put(layer.target);
    }

    fn pop_filter_layer(&mut self) {
        let Some(layer) = self.stack.pop() else {
            return;
        };
        let LayerKind::Filter { filters, key } = layer.kind.clone() else {
            self.stack.push(layer);
            return;
        };
        layer.target.resolve(&self.gl);
        let (x, y, w, h) = (layer.ox, layer.oy, layer.target.w, layer.target.h);
        let mut result = layer.target;
        for f in &filters {
            result = filters::apply(self, result, f);
        }
        if !filters.is_empty() {
            self.reset_state();
        }
        self.bind_top();
        blend::apply(&self.gl, BlendMode::Normal);
        self.composite(result.tex, None, x, y, w, h, 0);
        match key {
            Some(k) => {
                self.layers.drop_key(&mut self.pool, k);
                result.last_used = self.pool.frame;
                self.layers.map.insert(k, cache::CachedLayer { target: result, w, h });
            }
            None => self.pool.put(result),
        }
        self.bind_top();
    }

    fn run(&mut self, list: &CommandList) {
        for cmd in &list.commands {
            if self.skip > 0 {
                match cmd {
                    Command::PushLayer { .. } => self.skip += 1,
                    Command::PopLayer => self.skip -= 1,
                    _ => {}
                }
                continue;
            }
            match cmd {
                Command::DrawShape { shape, bucket, transform, cxform } => {
                    if !cxform.is_invisible() || self.top().mask.stencil_only() {
                        self.draw_shape(*shape, *bucket, transform, cxform);
                    }
                }
                Command::DrawBitmap { bitmap, transform, cxform, smoothed } => {
                    if !cxform.is_invisible() || self.top().mask.stencil_only() {
                        self.draw_bitmap(*bitmap, transform, cxform, *smoothed);
                    }
                }
                Command::PushMask => {
                    self.stack.last_mut().unwrap().mask.push();
                    self.top().mask.apply(&self.gl);
                }
                Command::ActivateMask => {
                    self.stack.last_mut().unwrap().mask.activate();
                    self.top().mask.apply(&self.gl);
                }
                Command::DeactivateMask => {
                    self.stack.last_mut().unwrap().mask.deactivate();
                    self.top().mask.apply(&self.gl);
                }
                Command::PopMask => {
                    self.stack.last_mut().unwrap().mask.pop();
                    self.top().mask.apply(&self.gl);
                }
                Command::PushBlend(mode) => {
                    let (ox, oy, w, h) = {
                        let t = self.top();
                        (t.ox, t.oy, t.target.w, t.target.h)
                    };
                    self.push_layer(ox, oy, w, h, LayerKind::Blend(*mode));
                }
                Command::PopBlend => self.pop_blend(),
                Command::PushLayer { filters, bounds, cache_key } => {
                    let Some((x, y, w, h)) = self.layer_rect(bounds) else {
                        self.skip = 1;
                        continue;
                    };
                    if let Some(k) = cache_key {
                        let frame = self.pool.frame;
                        if let Some(c) = self.layers.map.get_mut(k) {
                            if c.w == w && c.h == h {
                                c.target.last_used = frame;
                                let tex = c.target.tex;
                                self.bind_top();
                                blend::apply(&self.gl, BlendMode::Normal);
                                self.composite(tex, None, x, y, w, h, 0);
                                self.skip = 1;
                                continue;
                            }
                        }
                    }
                    self.push_layer(x, y, w, h, LayerKind::Filter { filters: filters.clone(), key: *cache_key });
                }
                Command::PopLayer => self.pop_filter_layer(),
                Command::DropCache(k) => self.layers.drop_key(&mut self.pool, *k),
            }
        }
        // Unbalanced input: unwind to the main layer.
        while self.stack.len() > 1 {
            match self.top().kind {
                LayerKind::Blend(_) => self.pop_blend(),
                _ => self.pop_filter_layer(),
            }
        }
        self.skip = 0;
    }
}

impl GlBackend {
    fn delete_bitmap(&mut self, bitmap: BitmapHandle) {
        if let Some(t) = self.bitmaps.get_mut(bitmap.0 as usize).and_then(Option::take) {
            if self.state.tex0 == Some(t.tex) {
                self.state.tex0 = None;
            }
            unsafe {
                #[cfg(feature = "avm2")]
                if let Some(fbo) = t.fbo {
                    self.gl.delete_framebuffer(fbo);
                }
                self.gl.delete_texture(t.tex);
            }
        }
    }

    /// Fills a texture with an image's pixels.
    fn upload_image(&mut self, tex: glow::Texture, image: &Rgba8Image) {
        self.state.tex0 = None;
        let (w, h) = (image.width.clamp(1, self.max_texture), image.height.clamp(1, self.max_texture));
        let gl = &self.gl;
        let cut: Vec<u8>;
        let data: &[u8] = if w == image.width && h == image.height {
            &image.premultiplied
        } else {
            // Larger than the GPU allows: keep the top-left part.
            let mut d = vec![0u8; (w * h * 4) as usize];
            for y in 0..h.min(image.height) as usize {
                let src = y * image.width as usize * 4;
                let n = w.min(image.width) as usize * 4;
                d[y * w as usize * 4..][..n].copy_from_slice(&image.premultiplied[src..src + n]);
            }
            cut = d;
            &cut
        };
        unsafe {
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
                glow::PixelUnpackData::Slice(Some(data)),
            );
        }
    }
}

impl RenderBackend for GlBackend {
    fn register_shape(&mut self, shape: &ShapeDef, library: &dyn BitmapLookup) -> ShapeHandle {
        let src = ShapeSource::new(shape, library);
        for paint in src.fills.iter().chain(src.line_paints.iter()).flatten() {
            if let Paint::Gradient { gradient, .. } = paint {
                self.ramps.for_gradient(&self.gl, gradient);
                self.state.tex0 = None;
            }
        }
        let entry = ShapeEntry { src, meshes: IntMap::default() };
        if let Some(i) = self.free_shapes.pop() {
            self.shapes[i as usize] = Some(entry);
            ShapeHandle(i)
        } else {
            self.shapes.push(Some(entry));
            ShapeHandle(self.shapes.len() as u32 - 1)
        }
    }

    fn release_shape(&mut self, shape: ShapeHandle) {
        #[cfg(feature = "avm2")]
        self.settle(later::Need::shape(shape));
        if let Some(slot) = self.shapes.get_mut(shape.0 as usize) {
            if let Some(e) = slot.take() {
                for m in e.meshes.into_values() {
                    if self.state.vao == Some(m.vao) {
                        self.state.vao = None;
                    }
                    unsafe {
                        self.gl.delete_vertex_array(m.vao);
                        self.gl.delete_buffer(m.vbo);
                        self.gl.delete_buffer(m.ibo);
                    }
                }
                self.free_shapes.push(shape.0);
            }
        }
    }

    fn register_bitmap(&mut self, image: &Rgba8Image) -> BitmapHandle {
        let tex = unsafe { self.gl.create_texture().expect("texture") };
        self.upload_image(tex, image);
        self.bitmaps.push(Some(Tex {
            #[cfg(feature = "avm2")]
            fbo: None,
            tex,
            w: image.width,
            h: image.height,
        }));
        BitmapHandle(self.bitmaps.len() as u32 - 1)
    }

    fn update_bitmap(&mut self, bitmap: BitmapHandle, image: &Rgba8Image) -> bool {
        #[cfg(feature = "avm2")]
        self.settle(later::Need::write(bitmap));
        let Some(Some(t)) = self.bitmaps.get(bitmap.0 as usize) else {
            return false;
        };
        let tex = t.tex;
        self.upload_image(tex, image);
        true
    }

    fn release_bitmap(&mut self, bitmap: BitmapHandle) {
        #[cfg(feature = "avm2")]
        if !self.forget(bitmap) {
            return;
        }
        self.delete_bitmap(bitmap);
    }

    #[cfg(feature = "avm2")]
    fn threshold_bitmap(&mut self, dest: BitmapHandle, op: flint_core::render::Threshold) -> Option<u32> {
        let mut need = later::Need::write(dest);
        need.reads.insert(op.source.0);
        self.settle(need);
        self.threshold(dest, op)
    }

    #[cfg(feature = "avm2")]
    fn edit_bitmap(&mut self, dest: BitmapHandle, clip: [i32; 4], op: flint_core::render::BitmapOp<'_>) -> bool {
        use flint_core::render::BitmapOp;
        if self.put_off(dest, clip, &op) {
            return true;
        }
        let mut need = later::Need::write(dest);
        match &op {
            BitmapOp::Draw(list) => self.settle_list(list),
            BitmapOp::Blit { source, .. } | BitmapOp::Filter { source, .. } => {
                need.reads.insert(source.0);
            }
            BitmapOp::Fill(_) => {}
        }
        self.settle(need);
        self.bitmap_op(dest, clip, op).is_some()
    }

    #[cfg(feature = "avm2")]
    fn read_bitmap(&mut self, bitmap: BitmapHandle, out: &mut Rgba8Image) -> bool {
        self.settle(later::Need::read(bitmap));
        self.read_texture(bitmap, out).is_some()
    }

    #[cfg(feature = "avm2")]
    fn idle(&mut self, more: &mut dyn FnMut() -> bool) {
        self.paint_waiting(more);
    }

    fn draw_to_image(&mut self, list: &CommandList) -> Option<Rgba8Image> {
        #[cfg(feature = "avm2")]
        self.settle_list(list);
        let target = self.render_image(list)?;
        let (w, h) = (target.w, target.h);
        let row = w as usize * 4;
        let mut up = vec![0u8; row * h as usize];
        unsafe {
            let gl = &self.gl;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.fbo));
            gl.read_pixels(0, 0, w as i32, h as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut up)));
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        }
        self.pool.put(target);
        // GL rows run bottom to top.
        let premultiplied = up.chunks_exact(row).rev().flatten().copied().collect();
        Some(Rgba8Image { width: w, height: h, premultiplied })
    }

    fn submit(&mut self, list: &CommandList) {
        #[cfg(feature = "avm2")]
        self.settle_list(list);
        self.pool.frame += 1;
        let (w, h) = (self.width.max(1), self.height.max(1));
        let main = self.pool.get(&self.gl, w, h, self.samples(), true);
        let gl = &self.gl;
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(main.draw_fbo()));
            gl.viewport(0, 0, w as i32, h as i32);
            gl.color_mask(true, true, true, true);
            gl.disable(glow::STENCIL_TEST);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.clear_color(0.0, 0.0, 0.0, 1.0);
            gl.stencil_mask(0xff);
            gl.clear_stencil(0);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
            let s = &list.stage;
            if !s.is_empty() {
                let x0 = s.x0.round().max(0.0) as i32;
                let y0 = s.y0.round().max(0.0) as i32;
                let x1 = (s.x1.round() as i32).min(w as i32);
                let y1 = (s.y1.round() as i32).min(h as i32);
                if x1 > x0 && y1 > y0 {
                    gl.enable(glow::SCISSOR_TEST);
                    gl.scissor(x0, h as i32 - y1, x1 - x0, y1 - y0);
                    let bg = list.background;
                    gl.clear_color(bg.r as f32 / 255.0, bg.g as f32 / 255.0, bg.b as f32 / 255.0, 1.0);
                    gl.clear(glow::COLOR_BUFFER_BIT);
                    gl.disable(glow::SCISSOR_TEST);
                }
            }
        }
        self.stack.push(Layer { target: main, ox: 0, oy: 0, kind: LayerKind::Main, mask: MaskState::default() });
        self.reset_state();
        self.bind_top();
        blend::apply(&self.gl, BlendMode::Normal);
        self.run(list);
        let main = self.stack.pop().expect("main layer").target;
        unsafe {
            let gl = &self.gl;
            gl.bind_vertex_array(None);
            self.state.vao = None;
            gl.disable(glow::STENCIL_TEST);
            gl.color_mask(true, true, true, true);
        }
        // The canvas has no alpha channel, and a multisampled blit cannot
        // change format: resolve, then copy the texture's framebuffer.
        main.resolve(&self.gl);
        unsafe {
            let gl = &self.gl;
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(main.fbo));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, None);
            gl.blit_framebuffer(0, 0, w as i32, h as i32, 0, 0, w as i32, h as i32, glow::COLOR_BUFFER_BIT, glow::NEAREST);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        }
        self.pool.put(main);
        self.layers.trim(&mut self.pool);
        if self.pool.frame % 60 == 0 {
            self.pool.trim(&self.gl);
        }
    }

    fn resize(&mut self, width_px: u32, height_px: u32) {
        self.width = width_px.max(1);
        self.height = height_px.max(1);
    }

    fn set_quality(&mut self, quality: Quality) {
        self.quality = quality;
    }
}

impl GlBackend {
    fn render_image(&mut self, list: &CommandList) -> Option<Target> {
        let (w, h) = (list.viewport.width_px, list.viewport.height_px);
        if w == 0 || h == 0 || w > self.max_texture || h > self.max_texture {
            return None;
        }
        let target = self.pool.get(&self.gl, w, h, self.samples(), true);
        unsafe {
            let gl = &self.gl;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.draw_fbo()));
            gl.viewport(0, 0, w as i32, h as i32);
            gl.color_mask(true, true, true, true);
            gl.disable(glow::STENCIL_TEST);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.stencil_mask(0xff);
            gl.clear_stencil(0);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
        }
        self.stack.push(Layer { target, ox: 0, oy: 0, kind: LayerKind::Main, mask: MaskState::default() });
        self.reset_state();
        self.bind_top();
        blend::apply(&self.gl, BlendMode::Normal);
        self.run(list);
        let target = self.stack.pop().expect("image layer").target;
        unsafe {
            self.gl.bind_vertex_array(None);
            self.state.vao = None;
            self.gl.disable(glow::STENCIL_TEST);
            self.gl.color_mask(true, true, true, true);
        }
        target.resolve(&self.gl);
        Some(target)
    }
}
