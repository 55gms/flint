//! Writes `census.json` and `CENSUS.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use serde::Serialize;

use crate::collect::GameCensus;

#[derive(Serialize)]
struct CensusFile<'a> {
    generated: String,
    games: &'a [GameCensus],
}

/// Today's date (UTC) as `YYYY-MM-DD`.
pub fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}

/// Tags the census found malformed in the SWF itself, checked against the
/// SWF 19 spec. (game id prefix, tag, reason).
const KNOWN_MALFORMED: &[(&str, &str, &str)] = &[
    (
        "*",
        "DefineFont3",
        "HasLayout is clear, yet the encoder wrote the layout block (ascent, descent, leading, advances, bounds, kerning count) after the code table. SWF 19 reads layout only with HasLayout, so those bytes are left over; the font parses correctly.",
    ),
    (
        "gunblood",
        "PlaceObject2",
        "Zero padding after a correct clip-actions end flag (every left-over byte is 0x00).",
    ),
    (
        "henry-stickmin-stealing-the-diamond",
        "DefineShape",
        "Five DefineShape tags (ids 616-620, placed by sprite 621) carry a fill style of type 0x08, which SWF 19 does not define (after a 0x43 bitmap fill with bitmap id 0xFFFF). Ruffle, Lightspark and Gnash reject the same tag; these characters cannot be drawn by any player that follows the spec.",
    ),
];

/// Every game with its nested SWFs, flattened for counting.
fn with_nested(g: &GameCensus) -> Vec<&GameCensus> {
    let mut out = vec![g];
    for n in &g.nested {
        out.extend(with_nested(n));
    }
    out
}

type Rows = BTreeMap<String, (BTreeSet<String>, u64)>;

fn rows_from(games: &[GameCensus], get: impl Fn(&GameCensus) -> Vec<(String, u64)>) -> Rows {
    let mut rows: Rows = BTreeMap::new();
    for g in games {
        for part in with_nested(g) {
            for (k, n) in get(part) {
                let e = rows.entry(k).or_default();
                e.0.insert(g.id.clone());
                e.1 += n;
            }
        }
    }
    rows
}

fn map_rows(games: &[GameCensus], f: fn(&GameCensus) -> &BTreeMap<String, u32>) -> Rows {
    rows_from(games, |g| f(g).iter().map(|(k, v)| (k.clone(), *v as u64)).collect())
}

fn set_rows(games: &[GameCensus], f: fn(&GameCensus) -> &BTreeSet<String>) -> Rows {
    rows_from(games, |g| f(g).iter().map(|k| (k.clone(), 1)).collect())
}

fn md_escape(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ").replace('\r', " ")
}

fn section(out: &mut String, title: &str, rows: &Rows, limit: Option<usize>) {
    let _ = writeln!(out, "## {title}\n");
    if rows.is_empty() {
        let _ = writeln!(out, "None in the corpus.\n");
        return;
    }
    let mut v: Vec<_> = rows.iter().collect();
    v.sort_by(|a, b| b.1.0.len().cmp(&a.1.0.len()).then(b.1.1.cmp(&a.1.1)).then(a.0.cmp(b.0)));
    let total = v.len();
    if let Some(l) = limit {
        if total > l {
            let _ = writeln!(
                out,
                "{total} items; the {l} used by the most games are listed (all are in census.json).\n"
            );
            v.truncate(l);
        }
    }
    let _ = writeln!(out, "| Item | Games | Uses | Which |\n|---|---:|---:|---|");
    for (k, (games, uses)) in v {
        let list: Vec<&str> = games.iter().map(|s| s.as_str()).collect();
        let _ = writeln!(
            out,
            "| `{}` | {} | {} | {} |",
            md_escape(k),
            games.len(),
            uses,
            list.join(", ")
        );
    }
    out.push('\n');
}

pub fn write(dir: &Path, games: &[GameCensus]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let generated = today();
    let json = serde_json::to_string_pretty(&CensusFile {
        generated: generated.clone(),
        games,
    })
    .map_err(std::io::Error::other)?;
    std::fs::write(dir.join("census.json"), json + "\n")?;

    let mut out = String::new();
    let avm2 = games.iter().filter(|g| g.avm == "avm2").count();
    let _ = writeln!(out, "# SWF feature census\n");
    let _ = writeln!(
        out,
        "Generated {generated} by `flint-census run` over {} games ({} AVM1, {avm2} AVM2). Counts include SWFs nested in DefineBinaryData. Each row gives how many games use the item, how many times it occurs in all, and which games.\n",
        games.len(),
        games.len() - avm2
    );

    let _ = writeln!(out, "## Games with errors or unconsumed tags\n");
    let mut any = false;
    for g in games {
        let parts = with_nested(g);
        let errors: Vec<_> = parts.iter().flat_map(|p| p.errors.iter()).collect();
        let unconsumed: Vec<_> = parts.iter().flat_map(|p| p.unconsumed.iter()).collect();
        if errors.is_empty() && unconsumed.is_empty() {
            continue;
        }
        any = true;
        let _ = writeln!(out, "### {}\n", g.id);
        for e in &errors {
            let _ = writeln!(out, "- error: {}", md_escape(e));
        }
        let mut by_tag: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for u in &unconsumed {
            by_tag
                .entry(u.tag.as_str())
                .or_default()
                .push(format!("{} (+{})", u.offset, u.left));
        }
        for (tag, list) in by_tag {
            let _ = writeln!(
                out,
                "- unconsumed: {tag} x{}: offset (bytes left) {}",
                list.len(),
                list.join(", ")
            );
        }
        out.push('\n');
    }
    if !any {
        let _ = writeln!(out, "None.\n");
    }

    let _ = writeln!(out, "## Known malformed tags\n");
    let _ = writeln!(out, "| Game | Tag | Reason |\n|---|---|---|");
    for (game, tag, why) in KNOWN_MALFORMED {
        let game = if *game == "*" { "any" } else { game };
        let _ = writeln!(out, "| {game} | {tag} | {why} |");
    }
    out.push('\n');

    let _ = writeln!(out, "## Games\n");
    let _ = writeln!(
        out,
        "| Game | Player | SWF | AVM | Compression | Stage | FPS | Bytes | Nested |\n|---|---|---:|---|---|---|---:|---:|---:|"
    );
    for g in games {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {}x{} | {} | {} | {} |",
            g.id,
            g.player,
            g.swf_version,
            g.avm,
            g.compression,
            g.stage[0],
            g.stage[1],
            g.frame_rate,
            g.bytes,
            g.nested.len()
        );
    }
    out.push('\n');

    section(&mut out, "Tags", &map_rows(games, |g| &g.tags), None);
    section(&mut out, "AVM1 actions", &map_rows(games, |g| &g.avm1_actions), None);
    section(&mut out, "AVM1 names", &map_rows(games, |g| &g.avm1_names), Some(400));
    section(&mut out, "AVM2 opcodes", &map_rows(games, |g| &g.avm2_ops), None);
    section(&mut out, "AVM2 classes", &map_rows(games, |g| &g.avm2_classes), Some(400));
    section(&mut out, "AVM2 members", &map_rows(games, |g| &g.avm2_members), Some(400));
    section(&mut out, "Fills", &map_rows(games, |g| &g.fills), None);
    section(&mut out, "Filters", &map_rows(games, |g| &g.filters), None);
    section(&mut out, "Blend modes", &map_rows(games, |g| &g.blend_modes), None);
    section(&mut out, "Bitmaps", &map_rows(games, |g| &g.bitmap_kinds), None);
    section(&mut out, "Event sounds", &map_rows(games, |g| &g.sound_formats), None);
    section(&mut out, "Stream sounds", &map_rows(games, |g| &g.stream_formats), None);
    section(&mut out, "Video codecs", &map_rows(games, |g| &g.video_codecs), None);
    section(&mut out, "Device fonts", &set_rows(games, |g| &g.device_fonts), None);
    section(&mut out, "External SWFs", &set_rows(games, |g| &g.external_swfs), None);

    std::fs::write(dir.join("CENSUS.md"), out)
}
