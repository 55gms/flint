//! The stencil mask stack. Each target counts nested masks in its stencil:
//! drawing a mask increments pixels at the current level, content then
//! draws where the stencil equals the new level, and drawing the mask
//! again decrements it. Up to 255 levels fit; Flash content nests far less.

use glow::HasContext;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MaskMode {
    /// Ordinary drawing, clipped to `level`.
    #[default]
    Draw,
    /// Drawing a mask shape onto the stencil.
    Push,
    /// Taking a mask shape off the stencil.
    Pop,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct MaskState {
    pub level: u32,
    pub mode: MaskMode,
}

impl MaskState {
    pub fn push(&mut self) {
        self.mode = MaskMode::Push;
    }

    pub fn activate(&mut self) {
        self.level += 1;
        self.mode = MaskMode::Draw;
    }

    pub fn deactivate(&mut self) {
        self.mode = MaskMode::Pop;
    }

    pub fn pop(&mut self) {
        self.level = self.level.saturating_sub(1);
        self.mode = MaskMode::Draw;
    }

    /// True while draws only change the stencil.
    pub fn stencil_only(&self) -> bool {
        self.mode != MaskMode::Draw
    }

    /// Sets the GL colour and stencil state for the next draws.
    pub fn apply(&self, gl: &glow::Context) {
        unsafe {
            if self.level == 0 && self.mode == MaskMode::Draw {
                gl.disable(glow::STENCIL_TEST);
                gl.color_mask(true, true, true, true);
                return;
            }
            gl.enable(glow::STENCIL_TEST);
            gl.stencil_mask(0xff);
            gl.stencil_func(glow::EQUAL, self.level as i32, 0xff);
            match self.mode {
                MaskMode::Draw => {
                    gl.color_mask(true, true, true, true);
                    gl.stencil_op(glow::KEEP, glow::KEEP, glow::KEEP);
                }
                MaskMode::Push => {
                    gl.color_mask(false, false, false, false);
                    gl.stencil_op(glow::KEEP, glow::KEEP, glow::INCR);
                }
                MaskMode::Pop => {
                    gl.color_mask(false, false, false, false);
                    gl.stencil_func(glow::EQUAL, self.level as i32 + 1, 0xff);
                    gl.stencil_op(glow::KEEP, glow::KEEP, glow::DECR);
                }
            }
        }
    }
}
