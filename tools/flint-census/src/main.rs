//! flint-census: runs flint-swf over the hosted SWF corpus.
//!
//! `flint-census run [--corpus corpus] [--out census]` writes
//! `census.json` and `CENSUS.md`; `flint-census check [--corpus corpus]`
//! runs the chunk-equality, truncation and byte-flip passes. Both exit
//! non-zero on failure. `flint-census sheet [--game <id|all>] [--out
//! bench/out/sheets]` writes library contact sheet SWFs for Ruffle, and
//! `flint-census frame1 [--out bench/out/scripts.json]` lists the games
//! whose frame at 1500 ms depends on scripts (see `sheet.rs`).

mod abc;
mod check;
mod collect;
mod coverage;
mod dump;
mod play;
mod report;
mod sheet;
mod stalls;
mod verify;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use sha2::{Digest, Sha256};

struct Entry {
    id: String,
    player: String,
    path: PathBuf,
}

fn arg(args: &[String], name: &str, default: &str) -> String {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
        .unwrap_or_else(|| default.to_string())
}

/// The manifest's `ok` entries, with files looked up in `corpus`.
fn entries(corpus: &Path) -> Result<Vec<Entry>, String> {
    let path = corpus.join("manifest.json");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let list = v.as_array().ok_or("manifest is not a list")?;
    let mut out = Vec::new();
    for e in list {
        if e["status"] != "ok" {
            continue;
        }
        let id = e["id"].as_str().unwrap_or_default().to_string();
        let file = e["file"].as_str().unwrap_or_default();
        let name = Path::new(file).file_name().map(PathBuf::from).unwrap_or_default();
        out.push(Entry {
            player: e["player"].as_str().unwrap_or_default().to_string(),
            path: corpus.join(name),
            id,
        });
    }
    Ok(out)
}

fn run(corpus: &Path, out: &Path) -> Result<(), String> {
    let mut games = Vec::new();
    for e in entries(corpus)? {
        let bytes = std::fs::read(&e.path).map_err(|err| format!("{}: {err}", e.path.display()))?;
        let g = collect::collect(&e.id, &e.player, &bytes);
        let nested_errors: usize = g.nested.iter().map(|n| n.errors.len()).sum();
        println!(
            "{:40} {} v{:2} {} errors, {} unconsumed, {} nested",
            g.id,
            g.avm,
            g.swf_version,
            g.errors.len() + nested_errors,
            g.unconsumed.len(),
            g.nested.len()
        );
        games.push(g);
    }
    report::write(out, &games).map_err(|e| format!("{}: {e}", out.display()))?;
    let avm2 = games.iter().filter(|g| g.avm == "avm2").count();
    println!(
        "{} games: {} avm1, {avm2} avm2; wrote {}",
        games.len(),
        games.len() - avm2,
        out.display()
    );
    Ok(())
}

fn check(corpus: &Path) -> Result<bool, String> {
    let list = entries(corpus)?;
    let mut ok = 0;
    for e in &list {
        let bytes = std::fs::read(&e.path).map_err(|err| format!("{}: {err}", e.path.display()))?;
        let seed: [u8; 32] = Sha256::digest(&bytes).into();
        let result = check::chunk_equality(&bytes)
            .and_then(|_| check::truncation(&bytes))
            .and_then(|_| check::byte_flips(&bytes, seed));
        match result {
            Ok(()) => {
                ok += 1;
                println!("ok    {}", e.id);
            }
            Err(why) => println!("FAIL  {}: {why}", e.id),
        }
    }
    println!("{ok}/{} ok", list.len());
    Ok(ok == list.len())
}

/// The SWF named by `--file`, or the corpus file of `--game`.
fn bytes_of(corpus: &Path, args: &[String]) -> Result<Vec<u8>, String> {
    let file = arg(args, "--file", "");
    let path = if file.is_empty() {
        let id = arg(args, "--game", "");
        entries(corpus)?.into_iter().find(|e| e.id == id).ok_or(format!("no game {id}"))?.path
    } else {
        PathBuf::from(file)
    };
    std::fs::read(&path).map_err(|err| format!("{}: {err}", path.display()))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let corpus = PathBuf::from(arg(&args, "--corpus", "corpus"));
    let result = match args.first().map(String::as_str) {
        Some("run") => run(&corpus, Path::new(&arg(&args, "--out", "census"))).map(|_| true),
        Some("coverage") => coverage::run(
            Path::new(&arg(&args, "--census", "census/census.json")),
            Path::new(&arg(&args, "--out", "census/COVERAGE.md")),
        ),
        Some("check") => {
            // Panics are expected to be caught and reported, not printed.
            std::panic::set_hook(Box::new(|info| eprintln!("panic: {info}")));
            check(&corpus)
        }
        Some("sheet") => entries(&corpus).and_then(|list| {
            sheet::sheets(&list, &arg(&args, "--game", "all"), Path::new(&arg(&args, "--out", "bench/out/sheets")))
        }),
        Some("frame1") => entries(&corpus)
            .and_then(|list| sheet::frame1(&list, Path::new(&arg(&args, "--out", "bench/out/scripts.json")))),
        Some("actions") => entries(&corpus).and_then(|list| {
            let id = arg(&args, "--game", "");
            let e = list.iter().find(|e| e.id == id).ok_or(format!("no game {id}"))?;
            let bytes = std::fs::read(&e.path).map_err(|err| format!("{}: {err}", e.path.display()))?;
            print!("{}", dump::dump(&bytes)?);
            Ok(true)
        }),
        Some("abc") => bytes_of(&corpus, &args).and_then(|b| {
            print!("{}", abc::dump(&b, &arg(&args, "--method", ""))?);
            Ok(true)
        }),
        Some("verify") => bytes_of(&corpus, &args).and_then(|b| {
            print!("{}", verify::verify(&b)?);
            Ok(true)
        }),
        Some("play") => entries(&corpus).and_then(|list| {
            let id = arg(&args, "--game", "");
            let e = list.iter().find(|e| e.id == id).ok_or(format!("no game {id}"))?;
            let bytes = std::fs::read(&e.path).map_err(|err| format!("{}: {err}", e.path.display()))?;
            let frames = arg(&args, "--frames", "100").parse().unwrap_or(100);
            let depth = arg(&args, "--depth", "3").parse().unwrap_or(3);
            let url = arg(&args, "--url", &format!("file:///{id}.swf"));
            let seed = match arg(&args, "--seed", "").as_str() {
                "" => None,
                f => Some(std::fs::read_to_string(f).map_err(|err| format!("{f}: {err}"))?),
            };
            let assets = corpus.join("net").join(&id);
            let profile = args.iter().any(|a| a == "--profile");
            let input = arg(&args, "--input", "");
            print!("{}", play::play(&bytes, frames, &input, depth, &url, seed.as_deref(), &assets, profile));
            Ok(true)
        }),
        Some("stalls") => entries(&corpus).and_then(|list| {
            let game = arg(&args, "--game", "all");
            let decode_ms = arg(&args, "--decode-ms", "40").parse().unwrap_or(40.0);
            let secs = arg(&args, "--secs", "60").parse().unwrap_or(60.0);
            for e in list.iter().filter(|e| game == "all" || e.id == game) {
                let bytes = std::fs::read(&e.path).map_err(|err| format!("{}: {err}", e.path.display()))?;
                print!("{}", stalls::stalls(&e.id, &bytes, &corpus.join("net").join(&e.id), decode_ms, secs));
            }
            Ok(true)
        }),
        _ => {
            eprintln!("usage: flint-census <run|coverage|check|sheet|frame1|actions|abc|verify|play|stalls> [--corpus DIR] [--out DIR] [--game ID]");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("flint-census: {e}");
            ExitCode::FAILURE
        }
    }
}
