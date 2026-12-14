//! Blend modes. Normal, Layer, Multiply, Screen, Add, Subtract, Lighten and
//! Darken composite with GL blend equations (premultiplied colour);
//! Difference, Invert, Alpha, Erase, Overlay and HardLight read a copy of
//! the backdrop in the composite shader.

use flint_swf::BlendMode;
use glow::HasContext;

/// Blend modes implemented by `shader_mode` and `apply`.
pub const SUPPORTED_BLEND_MODES: &[&str] = &[
    "Normal",
    "Layer",
    "Multiply",
    "Screen",
    "Lighten",
    "Darken",
    "Difference",
    "Add",
    "Subtract",
    "Invert",
    "Alpha",
    "Erase",
    "Overlay",
    "HardLight",
];

/// The composite shader's mode for a shader-blended mode, or `None` when GL
/// blending does it.
pub fn shader_mode(m: BlendMode) -> Option<i32> {
    Some(match m {
        BlendMode::Difference => 1,
        BlendMode::Invert => 2,
        BlendMode::Alpha => 3,
        BlendMode::Erase => 4,
        BlendMode::Overlay => 5,
        BlendMode::HardLight => 6,
        _ => return None,
    })
}

/// Sets the GL blend state for `m` (shader modes draw with blending off).
pub fn apply(gl: &glow::Context, m: BlendMode) {
    unsafe {
        if shader_mode(m).is_some() {
            gl.disable(glow::BLEND);
            return;
        }
        gl.enable(glow::BLEND);
        gl.blend_equation(glow::FUNC_ADD);
        match m {
            BlendMode::Multiply => gl.blend_func(glow::DST_COLOR, glow::ONE_MINUS_SRC_ALPHA),
            BlendMode::Screen => gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_COLOR),
            BlendMode::Add => gl.blend_func(glow::ONE, glow::ONE),
            BlendMode::Subtract => {
                gl.blend_equation_separate(glow::FUNC_REVERSE_SUBTRACT, glow::FUNC_ADD);
                gl.blend_func_separate(glow::ONE, glow::ONE, glow::ZERO, glow::ONE);
            }
            BlendMode::Lighten => gl.blend_equation_separate(glow::MAX, glow::FUNC_ADD),
            BlendMode::Darken => gl.blend_equation_separate(glow::MIN, glow::FUNC_ADD),
            _ => gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA),
        }
        if matches!(m, BlendMode::Lighten | BlendMode::Darken) {
            gl.blend_func_separate(glow::ONE, glow::ONE, glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
        }
    }
}
