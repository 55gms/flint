//! `flint-census coverage`: compares `census/census.json` (and the AS3 member
//! checklist in `crates/flint-avm2/COVERAGE.md`) against `flint_core::features()`
//! and `flint-render`'s dispatcher lists, writing `census/COVERAGE.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use serde::Deserialize;

use crate::collect::GameCensus;
use crate::report::today;

#[derive(Deserialize)]
struct CensusFile {
    games: Vec<GameCensus>,
}

fn with_nested(g: &GameCensus) -> Vec<&GameCensus> {
    let mut out = vec![g];
    for n in &g.nested {
        out.extend(with_nested(n));
    }
    out
}

type Rows = BTreeMap<String, (BTreeSet<String>, u64)>;

fn map_rows(games: &[GameCensus], f: fn(&GameCensus) -> &BTreeMap<String, u32>) -> Rows {
    let mut rows: Rows = BTreeMap::new();
    for g in games {
        for part in with_nested(g) {
            for (k, &v) in f(part) {
                let e = rows.entry(k.clone()).or_default();
                e.0.insert(g.id.clone());
                e.1 += v as u64;
            }
        }
    }
    rows
}

fn set_rows(games: &[GameCensus], f: fn(&GameCensus) -> &BTreeSet<String>) -> Rows {
    let mut rows: Rows = BTreeMap::new();
    for g in games {
        for part in with_nested(g) {
            for k in f(part) {
                let e = rows.entry(k.clone()).or_default();
                e.0.insert(g.id.clone());
                e.1 += 1;
            }
        }
    }
    rows
}

fn md_escape(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ").replace('\r', " ")
}

fn sort_rows(rows: &Rows) -> Vec<(&String, &(BTreeSet<String>, u64))> {
    let mut v: Vec<_> = rows.iter().collect();
    v.sort_by(|a, b| b.1.0.len().cmp(&a.1.0.len()).then(b.1.1.cmp(&a.1.1)).then(a.0.cmp(b.0)));
    v
}

/// Known Flash Player AS2 top-level classes/objects so any unimplemented one
/// referenced by a corpus game is caught as `✗`.
const KNOWN_AS2_BUILTINS: &[&str] = &[
    "Accessibility",
    "Array",
    "AsBroadcaster",
    "BitmapData",
    "Boolean",
    "Button",
    "Camera",
    "Color",
    "ColorTransform",
    "ContextMenu",
    "ContextMenuItem",
    "Date",
    "Error",
    "ExternalInterface",
    "FileReference",
    "FileReferenceList",
    "Function",
    "Key",
    "LoadVars",
    "LocalConnection",
    "Math",
    "Matrix",
    "Microphone",
    "Mouse",
    "MovieClip",
    "MovieClipLoader",
    "NetConnection",
    "NetStream",
    "Number",
    "Object",
    "Point",
    "PrintJob",
    "Rectangle",
    "Selection",
    "SharedObject",
    "Sound",
    "Stage",
    "String",
    "System",
    "TextField",
    "TextFormat",
    "TextSnapshot",
    "Transform",
    "Video",
    "XML",
    "XMLNode",
    "XMLSocket",
    "BlurFilter",
    "GlowFilter",
    "DropShadowFilter",
    "BevelFilter",
    "ColorMatrixFilter",
    "ConvolutionFilter",
    "DisplacementMapFilter",
    "GradientBevelFilter",
    "GradientGlowFilter",
];

/// Parses `crates/flint-avm2/COVERAGE.md` into `(class_name, members)` pairs.
fn parse_avm2_checklist(path: &Path) -> Vec<(String, Vec<String>)> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("- [ ] `").or_else(|| line.strip_prefix("- [x] `")) else {
            continue;
        };
        let Some((cls, after)) = rest.split_once('`') else {
            continue;
        };
        let mut members = Vec::new();
        if let Some((_, mlist)) = after.split_once("): ") {
            let mut cur = mlist;
            while let Some((_, tail)) = cur.split_once('`') {
                if let Some((m, next)) = tail.split_once('`') {
                    members.push(m.to_string());
                    cur = next;
                } else {
                    break;
                }
            }
        }
        out.push((cls.to_string(), members));
    }
    out
}

fn write_table(
    out: &mut String,
    title: &str,
    rows: &Rows,
    mut check: impl FnMut(&str) -> (bool, String),
    missing: &mut Vec<String>,
) {
    let _ = writeln!(out, "## {title}\n");
    if rows.is_empty() {
        let _ = writeln!(out, "None in the corpus.\n");
        return;
    }
    let _ = writeln!(out, "| Status | Item | Games | Uses | Notes |\n|---|---|---:|---:|---|");
    for (k, (games, uses)) in sort_rows(rows) {
        let (ok, note) = check(k);
        let mark = if ok { "✓" } else { "✗" };
        if !ok {
            missing.push(format!("{title}: {k}"));
        }
        let _ = writeln!(
            out,
            "| {mark} | `{}` | {} | {} | {} |",
            md_escape(k),
            games.len(),
            uses,
            md_escape(&note)
        );
    }
    out.push('\n');
}

pub fn run(census_path: &Path, out_path: &Path) -> Result<bool, String> {
    let text = std::fs::read_to_string(census_path).map_err(|e| format!("{}: {e}", census_path.display()))?;
    let census: CensusFile = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", census_path.display()))?;
    let games = &census.games;

    let f = flint_core::features();
    let render_fills: BTreeSet<&str> = flint_render::SUPPORTED_FILLS.iter().copied().collect();
    let render_filters: BTreeSet<&str> = flint_render::SUPPORTED_FILTERS.iter().copied().collect();
    let render_blends: BTreeSet<&str> = flint_render::SUPPORTED_BLEND_MODES.iter().copied().collect();

    let mut missing: Vec<String> = Vec::new();
    let mut body = String::new();

    // 1. Tags
    write_table(
        &mut body,
        "Tags",
        &map_rows(games, |g| &g.tags),
        |k| (f.tags.contains(k), if f.tags.contains(k) { "flint-core".into() } else { "missing".into() }),
        &mut missing,
    );

    // 2. AVM1 actions
    write_table(
        &mut body,
        "AVM1 actions",
        &map_rows(games, |g| &g.avm1_actions),
        |k| {
            (
                f.avm1_actions.contains(k),
                if f.avm1_actions.contains(k) { "flint-avm1/compile.rs".into() } else { "missing".into() },
            )
        },
        &mut missing,
    );

    // 3. AS2 built-in names (matched against live AVM1 globals/prototypes + known Flash AS2 classes)
    let all_avm1_names = map_rows(games, |g| &g.avm1_names);
    let known_as2: BTreeSet<&str> = KNOWN_AS2_BUILTINS.iter().copied().collect();
    let mut as2_rows: Rows = BTreeMap::new();
    for (name, stats) in &all_avm1_names {
        let is_builtin = f.avm1_builtins.contains(name)
            || known_as2.contains(name.as_str())
            || flint_avm1::ClipProp::from_name(name).is_some();
        if is_builtin {
            as2_rows.insert(name.clone(), stats.clone());
        }
    }
    write_table(
        &mut body,
        "AS2 built-in names",
        &as2_rows,
        |k| {
            let ok = f.avm1_builtins.contains(k)
                || f.avm1_builtins.iter().any(|b| b.eq_ignore_ascii_case(k));
            (ok, if ok { "flint-avm1/builtins".into() } else { "missing".into() })
        },
        &mut missing,
    );

    // 4. AVM2 opcodes
    write_table(
        &mut body,
        "AVM2 opcodes",
        &map_rows(games, |g| &g.avm2_ops),
        |k| {
            (
                f.avm2_ops.contains(k),
                if f.avm2_ops.contains(k) { "flint-avm2/lower.rs".into() } else { "missing".into() },
            )
        },
        &mut missing,
    );

    // 5. AS3 classes and members (all `flash.*` from census.json + top-level/member checklist from crates/flint-avm2/COVERAGE.md)
    let all_avm2_classes = map_rows(games, |g| &g.avm2_classes);
    let mut as3_classes: BTreeMap<String, (BTreeSet<String>, u64)> = BTreeMap::new();
    for (k, stats) in &all_avm2_classes {
        if k.starts_with("flash.") || f.avm2_classes.contains_key(k) {
            as3_classes.insert(k.clone(), stats.clone());
        }
    }
    let checklist = parse_avm2_checklist(Path::new("crates/flint-avm2/COVERAGE.md"));
    for (cls, _) in &checklist {
        as3_classes.entry(cls.clone()).or_default();
    }
    let checklist_map: BTreeMap<String, Vec<String>> = checklist.into_iter().collect();

    let _ = writeln!(body, "## AS3 classes and members\n");
    let _ = writeln!(body, "| Status | Class | Games | Missing members |\n|---|---|---:|---|");
    for (cls, (cgames, _)) in sort_rows(&as3_classes) {
        let reg = f.avm2_classes.get(cls);
        let mut miss_m: Vec<String> = Vec::new();
        if let Some(members) = checklist_map.get(cls) {
            for m in members {
                if !reg.is_some_and(|set| set.contains(m)) {
                    miss_m.push(m.clone());
                }
            }
        }
        let ok = reg.is_some() && miss_m.is_empty();
        if !ok {
            if reg.is_none() {
                missing.push(format!("AS3 class: {cls}"));
            } else {
                missing.push(format!("AS3 members on {cls}: {}", miss_m.join(", ")));
            }
        }
        let mark = if ok { "✓" } else { "✗" };
        let note = if reg.is_none() {
            "class missing".to_string()
        } else if miss_m.is_empty() {
            String::new()
        } else {
            miss_m.iter().map(|m| format!("`{m}`")).collect::<Vec<_>>().join(", ")
        };
        let _ = writeln!(body, "| {mark} | `{}` | {} | {} |", md_escape(cls), cgames.len(), note);
    }
    body.push('\n');

    // 6. Fills
    write_table(
        &mut body,
        "Fills",
        &map_rows(games, |g| &g.fills),
        |k| {
            let base = k.strip_prefix("morph ").unwrap_or(k);
            let base = base.strip_prefix("line ").unwrap_or(base);
            let ok = f.fills.contains(k) && render_fills.contains(base);
            (ok, if ok { "flint-render/tess.rs".into() } else { "missing".into() })
        },
        &mut missing,
    );

    // 7. Filters
    write_table(
        &mut body,
        "Filters",
        &map_rows(games, |g| &g.filters),
        |k| {
            let ok = f.filters.contains(k) && render_filters.contains(k);
            (ok, if ok { "flint-render/filters.rs".into() } else { "missing".into() })
        },
        &mut missing,
    );

    // 8. Blend modes
    write_table(
        &mut body,
        "Blend modes",
        &map_rows(games, |g| &g.blend_modes),
        |k| {
            let ok = f.blend_modes.contains(k) && render_blends.contains(k);
            (ok, if ok { "flint-render/blend.rs".into() } else { "missing".into() })
        },
        &mut missing,
    );

    // 9. Bitmaps
    write_table(
        &mut body,
        "Bitmaps",
        &map_rows(games, |g| &g.bitmap_kinds),
        |k| {
            let ok = f.bitmap_kinds.contains(k);
            (ok, if ok { "flint-core/bitmap.rs".into() } else { "missing".into() })
        },
        &mut missing,
    );

    // 10. Event sounds & Stream sounds
    write_table(
        &mut body,
        "Event sounds",
        &map_rows(games, |g| &g.sound_formats),
        |k| {
            let ok = f.sound_formats.contains(k);
            (ok, if ok { "flint-audio".into() } else { "missing".into() })
        },
        &mut missing,
    );
    write_table(
        &mut body,
        "Stream sounds",
        &map_rows(games, |g| &g.stream_formats),
        |k| {
            let ok = f.stream_formats.contains(k);
            (ok, if ok { "flint-audio/stream.rs".into() } else { "missing".into() })
        },
        &mut missing,
    );

    // 11. Video codecs
    let video_rows = map_rows(games, |g| &g.video_codecs);
    let _ = writeln!(body, "## Video codecs\n");
    if video_rows.is_empty() {
        let _ = writeln!(body, "No hosted game uses video.\n");
    } else {
        write_table(
            &mut body,
            "Video codecs (active)",
            &video_rows,
            |k| (f.video_codecs.contains(k), "flint-video".into()),
            &mut missing,
        );
    }

    // 12. Device fonts
    let font_dir = Path::new("assets/fonts");
    write_table(
        &mut body,
        "Device fonts",
        &set_rows(games, |g| &g.device_fonts),
        |k| {
            let face = flint_core::text::device_face(k, false);
            let file = f.device_fonts.get(face).map(String::as_str).unwrap_or("");
            let exists = !file.is_empty() && font_dir.join(format!("{file}.ttf")).exists();
            (exists, format!("mapped to `{file}`"))
        },
        &mut missing,
    );

    let mut out = String::new();
    let _ = writeln!(out, "# Flint census coverage\n");
    let _ = writeln!(
        out,
        "Generated {} by `flint-census coverage` against `flint_core::features()` and `flint-render`. Missing items: {}.\n",
        today(),
        missing.len()
    );
    if !missing.is_empty() {
        let _ = writeln!(out, "## Missing ({})\n", missing.len());
        for m in &missing {
            let _ = writeln!(out, "- ✗ {m}");
        }
        out.push('\n');
    }
    out.push_str(&body);

    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(out_path, out).map_err(|e| format!("{}: {e}", out_path.display()))?;

    println!("wrote {} ({} missing)", out_path.display(), missing.len());
    for m in &missing {
        println!("  ✗ {m}");
    }
    Ok(missing.is_empty())
}
