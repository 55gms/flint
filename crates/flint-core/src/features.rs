//! Registry of every feature implemented by the engine, gathered directly from
//! each crate's dispatchers and live VM native tables.

use std::collections::{BTreeMap, BTreeSet};

use crate::library::Library;
use crate::text::DEVICE_FILES;
use crate::Player;

/// Supported features reported by `features()`.
#[derive(Debug, Clone, Default)]
pub struct Features {
    pub tags: BTreeSet<String>,
    pub avm1_actions: BTreeSet<String>,
    pub avm1_builtins: BTreeSet<String>,
    pub avm2_ops: BTreeSet<String>,
    /// Class/function name -> registered instance, static and prototype members.
    pub avm2_classes: BTreeMap<String, BTreeSet<String>>,
    pub fills: BTreeSet<String>,
    pub filters: BTreeSet<String>,
    pub blend_modes: BTreeSet<String>,
    pub bitmap_kinds: BTreeSet<String>,
    pub sound_formats: BTreeSet<String>,
    pub stream_formats: BTreeSet<String>,
    pub video_codecs: BTreeSet<String>,
    pub device_fonts: Vec<String>,
}

/// Base fills implemented by core (`drawing.rs` / `morph.rs`) and `flint-render`.
const BASE_FILLS: &[&str] = &[
    "solid",
    "linear gradient (pad)",
    "linear gradient (reflect)",
    "linear gradient (repeat)",
    "radial gradient (pad)",
    "radial gradient (reflect)",
    "radial gradient (repeat)",
    "focal gradient (pad)",
    "focal gradient (reflect)",
    "focal gradient (repeat)",
    "bitmap (clipped, hard edges)",
    "bitmap (clipped, smoothed)",
    "bitmap (repeating, hard edges)",
    "bitmap (repeating, smoothed)",
];

const FILTERS: &[&str] = &[
    "Blur",
    "ColorMatrix",
    "Convolution",
    "DropShadow",
    "Glow",
    "GradientGlow",
    "Bevel",
    "GradientBevel",
];

const BLEND_MODES: &[&str] = &[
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

/// Builds the engine's supported feature registry from each crate's dispatchers
/// and native tables.
pub fn features() -> Features {
    let mut f = Features::default();

    for &t in Library::SUPPORTED_LIBRARY_TAGS
        .iter()
        .chain(Player::SUPPORTED_PLAYER_TAGS)
        .chain(Player::IGNORED_METADATA_TAGS)
    {
        f.tags.insert(t.to_string());
    }

    #[cfg(feature = "avm1")]
    {
        for &a in &flint_avm1::compile::supported_actions() {
            f.avm1_actions.insert(a.to_string());
        }
        for n in flint_avm1::Avm1::builtin_names() {
            f.avm1_builtins.insert(n);
        }
    }

    #[cfg(feature = "avm2")]
    {
        for &op in flint_avm2::lower::SUPPORTED_OPS {
            f.avm2_ops.insert(op.to_string());
        }
        let vm = flint_avm2::Avm2::new(&crate::avm2::packs());
        f.avm2_classes = vm.registered_definitions();
    }

    for prefix in ["", "line ", "morph ", "morph line "] {
        for &base in BASE_FILLS {
            f.fills.insert(format!("{prefix}{base}"));
        }
    }
    for &flt in FILTERS {
        f.filters.insert(flt.to_string());
    }
    for &bm in BLEND_MODES {
        f.blend_modes.insert(bm.to_string());
    }
    for &bk in Library::SUPPORTED_BITMAP_KINDS {
        f.bitmap_kinds.insert(bk.to_string());
    }
    for fmt in flint_audio::supported_formats() {
        f.sound_formats.insert(fmt.clone());
        f.stream_formats.insert(fmt);
    }
    f.device_fonts = DEVICE_FILES.iter().map(|s| s.to_string()).collect();

    f
}
