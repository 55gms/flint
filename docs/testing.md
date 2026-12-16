# Testing

Flint is tested against the games it has to run. There are three layers:

1. **Parser checks** on every corpus SWF: `flint-census check` ([development.md](development.md#the-corpus-and-the-census)).
2. **The bench** (`tools/bench/`): Playwright runs Flint and the player each game used before (Ruffle or WAFlash) side by side, compares what they draw, and measures load time, frame rate and memory.
3. **Hand playthroughs**: every game played on a release build, including a save and a reload, recorded in [`bench/PLAYTHROUGH.md`](../bench/PLAYTHROUGH.md).

## Setting up the bench

```sh
npm --prefix tools/bench ci
(cd tools/bench && npx playwright install chromium)
```

The bench loads Flint through `tools/bench/harness/flint.html`, which uses the bundled loader and both engines, so build all three first:

```sh
wasm-pack build crates/flint-web --target web --release --out-dir ../../web/pkg -- --features avm2
wasm-pack build crates/flint-web --target web --release --out-dir ../../web/pkg-avm1 -- --no-default-features
node loader/build.mjs
```

It also needs the corpus in `corpus/`. Everything the bench writes goes to `bench/out/` (ignored by git) unless `--out` says otherwise.

### The reference players

`ref` means the player the game's page used, as `corpus/manifest.json` records it: Ruffle (the pinned npm build, `@ruffle-rs/ruffle`) or WAFlash. Their harness pages are `tools/bench/harness/ruffle.html` and `waflash.html`.

Keep in mind what the references do and don't draw:

- The Ruffle build the harness loads draws no filters or blend modes. Flint leaves them out too (`plain`) when compared with it, unless `--filters` is given.
- WAFlash skips filters as well, and differs from Flash in some games (Papa's cups drawn empty, Learn to Fly 3 stuck in its menu, Plants vs. Zombies playing differently). A failed checkpoint against WAFlash needs a look by eye before it counts as a Flint bug.

## Determinism

Both players must do the same thing given the same input, or frames cannot be compared. In bench mode Flint draws random numbers from the same generator and seed as the Ruffle build on the bench (`flint-core/src/rng.rs`), and its clocks start at the same date. Replays run on a driven clock (`tools/bench/clock.js`): both players get the same time steps, so a slow machine does not change what a game does. Requests to other servers are blocked, since the games' own are gone, and offline `GET`s are answered from `corpus/net/<id>/`.

## Frame captures

Screenshot each player at fixed times after it is ready, then compare:

```sh
node tools/bench/capture.mjs --game all --player flint --at 1500,5000
node tools/bench/capture.mjs --game all --player ref   --at 1500,5000
node tools/bench/compare.mjs --at 1500
```

Captures go to `bench/out/<player>/<id>/<ms>.png`, at the game's aspect ratio fitted inside 800x600 so no player letterboxes. `compare.mjs` runs pixelmatch (threshold 0.1) and writes diff images to `bench/out/diff/<id>/` and the table `bench/out/compare.md`. A game passes within `--tolerance` percent of mismatched pixels (2 by default).

Untouched, most games sit on a menu, so this mostly checks loading and drawing. Games whose frame at a given time depends on scripts are listed by `flint-census frame1` (written to `bench/out/scripts.json`) and marked in the table.

## Contact sheets

To check drawing without scripts in the way, the bench compares every character of every game, one by one:

```sh
cargo run --release -p flint-census -- sheet --game all          # page SWFs for Ruffle, in bench/out/sheets/
node tools/bench/capture.mjs --sheet --game all --player flint   # web/sheet.html
node tools/bench/capture.mjs --sheet --game all --player ref
node tools/bench/compare.mjs --sheet [--tolerance 10]
```

Every shape, morph (at three ratios), bitmap and static text is drawn at x0.25, x1 and x8. `bench/out/sheet-compare.md` lists each cell over the tolerance, with a crop of Flint's cells over Ruffle's for each flagged character. What the last full run found, and why the remaining differences are Ruffle's, is in [`bench/RENDER-ISSUES.md`](../bench/RENDER-ISSUES.md).

## Recorded playthroughs

To test a game past its menu, record someone playing it once, then replay that input into both players:

```sh
node tools/bench/record.mjs --game <id> [--player ref|flint]
```

This opens a browser window at the bench's size. Play; press **F9** to mark a checkpoint (mark one after the game saves) and **F10** to finish. The script is written to `tools/bench/scripts/<id>.json`:

```json
{ "id": "...", "events": [{ "t": 1234, "type": "down", "x": 400, "y": 300 }], "checkpoints": [5000, 20000], "tolerance": 2, "notes": "" }
```

`t` is milliseconds from the player's `ready`; `type` is `move`, `down`, `up`, `keydown` or `keyup`; keys use `KeyboardEvent.code`. A script may name a different reference `player`, with `notes` saying why. Re-recording keeps the tolerance and notes, and an existing script is only replaced with `--force`.

Replay and compare:

```sh
node tools/bench/play.mjs --game all --player flint
node tools/bench/play.mjs --game all --player ref
node tools/bench/compare.mjs --checkpoints
```

`--game` also takes `avm1` or `avm2`. `play.mjs` captures `bench/out/<player>/<id>/cp<n>.png` at each checkpoint, the script errors Flint reported (`errors.json`), and the JS heap and engine memory at one minute and at the end (`memory.json`). A checkpoint passes when it is within the script's tolerance and Flint reported no errors. `--realtime` replays against the wall clock instead of the driven one.

## Performance

```sh
node tools/bench/perf.mjs --game all --player flint,ref --profile normal,chromebook --runs 3
```

For each game, player and profile, it measures:

| Metric | Meaning |
| --- | --- |
| `ttff_ms` | Time to first frame |
| `fps_avg`, `fps_p1` | Average and 1%-low frame rate, as the share of the movie's own frame rate the page kept up with |
| `mem_peak_mb` | Peak memory |
| `bytes_before_ff` | Bytes downloaded before the first frame |

The `chromebook` profile throttles the CPU 4x and the network to 20 Mbit/s with 40 ms latency. A game with a recorded script replays all of it in real time; one without runs untouched for `--idle` seconds (10 by default). Results go to `bench/perf/<profile>/<player>/<id>.json`. `--resume` skips games already measured, and `--shots <dir>` keeps a picture of where each run ended.

Some things to know when reading the numbers:

- The Papa's games wait on an advert until CONTINUE is clicked, so an unscripted run measures only their preloader. Their scripts in `tools/bench/scripts/papas-*.json` play each one into its first day.
- Frame rates are sensitive to other load on the machine. Rerun a surprising result on its own before acting on it.
- Files the reference players fetch from their CDN are served locally from `bench/.cdn/`. A run that had to fetch or compress a file for the first time is thrown away and repeated.

## The launch report

```sh
node tools/bench/report.mjs [--perf bench/perf] [--compare bench/out/compare.md] [--out bench/REPORT.md]
```

`report.mjs` collects the checkpoint comparison, the performance results, the size gates and the hand playthroughs into `bench/REPORT.md`, and exits 1 if any launch condition fails:

- every engine file is under its size budget and smaller than Ruffle's;
- each game passes its recorded checkpoints (or, without a recording, its hand playthrough) and its hand playthrough;
- on each profile, each game is no more than 5% worse than its old player on any metric;
- on the Chromebook profile, the median game's first frame comes at least 25% sooner, and its 1%-low frame rate is no worse.

## Hand playthroughs

Automated checks cannot tell whether a game is fun to play. Each hosted game is played through on the release build for at least 10 minutes or to its end, including a save and a reload, and ticked off in [`bench/PLAYTHROUGH.md`](../bench/PLAYTHROUGH.md) with who played it, when, and anything noticed.
