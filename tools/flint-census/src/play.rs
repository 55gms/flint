//! `flint-census play --game <id> --frames N [--input "f:op:args;..."]`:
//! runs a game natively in bench mode (fixed clock, seeded random) and
//! prints its trace output, script errors and, at the end, the display
//! tree. Input ops, applied before frame f: `m:x,y` (move, stage px),
//! `d` (down), `u` (up), `c:x,y` (move, down, up), `k:code` (key press), `kd:code`, `ku:code`.
//! A debugging aid for the player; it draws nothing.

use flint_core::display::{NodeId, NodeKind};
use flint_core::{Player, PlayerConfig, Request};
use std::fmt::Write;

pub fn play(bytes: &[u8], frames: u32, input: &str, depth: usize) -> String {
    let mut p = Player::new(PlayerConfig { bench: true, fonts: true, ..PlayerConfig::default() });
    let mut out = String::new();
    if let Err(e) = p.push_bytes(bytes).and_then(|_| p.finish_bytes()) {
        let _ = writeln!(out, "decode: {e}");
    }
    let mut ops: Vec<(u32, String)> = input
        .split(';')
        .filter(|s| !s.trim().is_empty())
        .filter_map(|s| {
            let (f, op) = s.trim().split_once(':')?;
            Some((f.parse().ok()?, op.to_string()))
        })
        .collect();
    ops.sort_by_key(|o| o.0);
    p.tick(0.0);
    for f in 1..=frames {
        for (_, op) in ops.iter().filter(|o| o.0 == f) {
            let (name, args) = op.split_once(':').unwrap_or((op, ""));
            let nums: Vec<f32> = args.split(',').filter_map(|n| n.trim().parse().ok()).collect();
            match name {
                "m" if nums.len() == 2 => p.mouse_move(nums[0], nums[1]),
                "d" => p.mouse_down(),
                "u" => p.mouse_up(),
                "c" if nums.len() == 2 => {
                    p.mouse_move(nums[0], nums[1]);
                    p.mouse_down();
                    p.mouse_up();
                }
                "k" if !nums.is_empty() => {
                    p.key_down(nums[0] as u8, 0);
                    p.key_up(nums[0] as u8, 0);
                }
                "kd" if !nums.is_empty() => p.key_down(nums[0] as u8, 0),
                "ku" if !nums.is_empty() => p.key_up(nums[0] as u8, 0),
                _ => {
                    let _ = writeln!(out, "bad op {op}");
                }
            }
        }
        p.step();
        for r in p.take_requests() {
            let _ = match r {
                Request::Trace(t) => writeln!(out, "[{f}] trace {t}"),
                Request::Error { kind, message } => writeln!(out, "[{f}] error {kind}: {message}"),
                Request::LoadFont { face, file } => {
                    match std::fs::read(format!("assets/fonts/{file}.ttf")) {
                        Ok(b) => p.add_device_font(face, &b),
                        Err(e) => {
                            let _ = writeln!(out, "font {file}: {e}");
                        }
                    }
                    Ok(())
                }
                other => writeln!(out, "[{f}] {other:?}"),
            };
        }
    }
    let _ = writeln!(out, "frame {} nodes {}", p.frame(), p.tree().len());
    tree(&mut out, &p, p.tree().root(), 0, depth);
    out
}

fn tree(out: &mut String, p: &Player, id: NodeId, level: usize, max: usize) {
    let Some(n) = p.tree().get(id) else { return };
    let kind = match &n.kind {
        NodeKind::Clip(c) => format!("clip {} f{}{}", c.sprite, c.frame, if c.playing { "" } else { " stopped" }),
        NodeKind::EditText(_) => match &n.text {
            Some(t) => {
                let f = t.format_at(0);
                format!(
                    "EditText {:?}{} [{} {}px #{:06x}{}{} box {:.0},{:.0} {:.0}x{:.0}]",
                    t.text().chars().take(60).collect::<String>(),
                    t.variable.as_ref().map(|v| format!(" var={v}")).unwrap_or_default(),
                    f.font,
                    f.size,
                    f.color,
                    if t.embed_fonts { " embed" } else { "" },
                    if t.html { " html" } else { "" },
                    t.bounds.x0 / 20.0,
                    t.bounds.y0 / 20.0,
                    (t.bounds.x1 - t.bounds.x0) / 20.0,
                    (t.bounds.y1 - t.bounds.y0) / 20.0
                )
            }
            None => "EditText".to_string(),
        },
        k => format!("{k:?}"),
    };
    let m = &n.matrix;
    let _ = writeln!(
        out,
        "{}{} {} {:?} at ({:.1},{:.1}){}{}",
        "  ".repeat(level),
        n.depth,
        kind,
        n.name.as_deref().unwrap_or(""),
        m.tx / 20.0,
        m.ty / 20.0,
        if n.visible { "" } else { " hidden" },
        if n.cxform.mult[3] != 1.0 { format!(" alpha {:.2}", n.cxform.mult[3]) } else { String::new() },
    );
    if level < max {
        for c in p.tree().children(id) {
            tree(out, p, c, level + 1, max);
        }
    }
}
