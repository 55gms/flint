# flint-census

The developer CLI. It works on the corpus (`corpus/`, see [docs/development.md](../../docs/development.md#the-corpus-and-the-census)) and runs natively, with no browser.

```sh
cargo run --release -p flint-census -- <command> [--corpus corpus] [options]
```

| Command | What it does |
| --- | --- |
| `run [--out census]` | Counts every feature the corpus uses; writes `census.json` and `CENSUS.md` |
| `coverage` | Checks the census against what the engine implements; writes `census/COVERAGE.md` |
| `check` | Parser robustness: chunking, truncation and flipped bytes on every SWF |
| `sheet [--game <id\|all>]` | Library contact sheets as SWFs, for Ruffle to draw on the bench |
| `frame1` | Lists games whose early frames depend on scripts |
| `actions --game <id>` | Prints every AVM1 action block |
| `abc --game <id> [--method <text>]` | Disassembles the AS3 code |
| `verify --game <id>` | Links and verifies every AS3 method without running it |
| `play --game <id> --frames N [--input ...]` | Runs a game headless and prints its traces, errors and display tree |
| `stalls [--game <id\|all>] [--decode-ms 40] [--secs 60]` | Plays games at 60 page frames a second (the bench's recorded playthroughs where there are some) and lists the frames where the player stalls: scripts and timeline, the draw list, first-time tessellation, and frames held for JPEGs a simulated decoder is still decoding. `PROFILE=1` adds the AS3 methods behind each long frame |

`abc` and `verify` also take `--file <path.swf>` for a SWF outside the corpus. Every command exits non-zero on failure.
