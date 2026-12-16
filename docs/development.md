# Development

## Prerequisites

- **Rust**, stable, through `rustup`. `rust-toolchain.toml` pins the channel and adds the `wasm32-unknown-unknown` target on first use.
- **[wasm-pack](https://rustwasm.github.io/wasm-pack/)**, which runs `wasm-bindgen` and `wasm-opt` for the browser builds.
- **Node 22** for the loader build, the dev server, the corpus fetcher and the bench.

## Repository layout

```
crates/          the engine (see docs/architecture.md)
loader/          flint.js, the shell UI and the WAFlash save import; bundled with esbuild
web/             dev.html (dev viewer) and sheet.html (library contact sheets); wasm builds land in web/pkg*
tools/
  flint-census/  developer CLI: census, parser checks, disassemblers, native runs
  bench/         Playwright bench: captures, comparisons, recordings, performance
  fetch-corpus.mjs, release.sh, size.mjs
assets/fonts/    Noto fonts that stand in for device fonts
corpus/          manifest.json (checked in); the SWFs themselves are fetched, not committed
census/          census.json, CENSUS.md, COVERAGE.md (generated, checked in)
bench/           bench notes and results; bench/out/ is scratch and ignored
```

## Building

The engine crates build natively, which is how `flint-census` runs games in a terminal:

```sh
cargo build --release
```

The browser player is `flint-web`, built with `wasm-pack`. The full engine (AVM1 and AVM2) goes to `web/pkg`, where the dev viewer looks for it:

```sh
wasm-pack build crates/flint-web --target web --release --out-dir ../../web/pkg -- --features avm2
```

Other builds:

```sh
# AVM1-only engine (what the loader uses for SWFs without ActionScript 3)
wasm-pack build crates/flint-web --target web --release --out-dir ../../web/pkg-avm1 -- --no-default-features

# Keep function names for the browser's profiler, and turn on the AS3 method profiler in the dev viewer
wasm-pack build crates/flint-web --target web --profiling --out-dir ../../web/pkg -- --features profiler

# The loader: loader/dist/flint.js, with shell.css inlined; fails if over 15 KB brotli
npm --prefix loader ci
node loader/build.mjs

# Size gates for the engines: 1.5 MB brotli for web/pkg, 0.8 MB for web/pkg-avm1
node tools/size.mjs
node tools/size.mjs --avm1
```

A debug build (`--dev`) works but runs games far slower than a release build; use `--profiling` when you want names in stack traces and profiles.

## Running

`tools/bench/serve.mjs` serves the repository root as static files:

```sh
node tools/bench/serve.mjs            # port 8787; --port to change it
```

### The dev viewer

`http://localhost:8787/web/dev.html` plays the corpus games with the build in `web/pkg`: pick a game, pause, step one frame, change quality, and read live stats (frame, frames loaded, display nodes, draw calls, bytes in, first-frame time). It talks to `FlintPlayer` directly, without the loader or the shell.

Query options:

| Option | What it does |
| --- | --- |
| `?game=<id>` | The corpus game to load. |
| `?movieUrl=<url>` | The URL the movie believes it came from, which also sets the SharedObject keys. Use the URL the old player was given to load saves made there. |
| `?seed=<json>` | `{"<localStorage key>": "<value>", …}` written before the first load, to bring in a save captured elsewhere. |
| `?bench=1` | Bench mode: seeded random numbers and a fixed clock. |

With a `--features profiler` build, an AS3 profiler panel lists the 20 methods with the most self time over the last second.

### Playing any SWF

The loader runs from source, unbundled, so a page in the repository can use it with the dev build. Save this as `web/try.html`, put your SWF next to it, and open `http://localhost:8787/web/try.html`:

```html
<!doctype html>
<div id="game" style="width: 800px; height: 600px"></div>
<script type="module">
  import { mount } from "/loader/flint.js";

  mount(document.getElementById("game"), {
    swf: "my-game.swf",
    engineBase: { full: { glue: "/web/pkg/flint_web.js", wasm: "/web/pkg/flint_web_bg.wasm" } },
    fontBase: "/assets/fonts/",
  });
</script>
```

With only `full` given, AVM1 movies run on the full engine too.

### Library contact sheets

`http://localhost:8787/web/sheet.html?game=<id>&page=<n>` draws every shape, morph (at three ratios), bitmap and static text of a corpus game at x0.25, x1 and x8, labelled with character ids. Add `&only=<char id>` for one character. It is the quickest way to look at how Flint draws a single asset; [testing.md](testing.md#contact-sheets) compares the sheets with Ruffle.

## The corpus and the census

The corpus is the set of SWFs the 55GMS site hosts. `corpus/manifest.json` lists each game's id, the player its page used, its URL and SHA-256. The SWFs are not committed.

1. **Fetch the corpus** (Node 22). The fetcher reads the game pages of a 55GMS checkout, downloads each SWF into `corpus/` and rewrites the manifest. It also caches, and checks the hashes of, the files Plants vs. Zombies downloads at run time (`corpus/net/pvz/`).

   ```sh
   node tools/fetch-corpus.mjs ~/code/55GMS
   ```

2. **Run the census.** It walks every SWF, including SWFs nested in `DefineBinaryData`, and counts every tag, action, AS3 opcode, class and member name, sound format, filter, blend mode and device font. It writes `census/census.json` and `census/CENSUS.md`, which lists at the top any game with a parse error or a tag with bytes left over.

   ```sh
   cargo run --release -p flint-census -- run [--corpus corpus] [--out census]
   ```

3. **Check coverage.** Compares the census, and the AS3 member checklist in `crates/flint-avm2/COVERAGE.md`, with what the engine implements (`flint_core::features()` and the renderer's lists), and writes `census/COVERAGE.md`. Anything the games use that Flint lacks is listed as missing.

   ```sh
   cargo run --release -p flint-census -- coverage
   ```

4. **Check the parser.** For every corpus file, the same tags must come out whatever the chunking of the input (1, 13 and 4096-byte pushes), and nothing may panic or hang on 16 truncated copies or a copy with 64 flipped bytes. It prints one line per file and `N/N ok`.

   ```sh
   cargo run --release -p flint-census -- check [--corpus corpus]
   ```

All `flint-census` commands exit non-zero on failure.

## Debugging tools

`flint-census` also has commands for reading what a game does. All take `--game <id>` from the corpus; `abc` and `verify` also take `--file <path.swf>`.

| Command | What it prints |
| --- | --- |
| `actions --game <id>` | Every AVM1 action block, headed by where it lives (frame, sprite, clip event, button). |
| `abc --game <id> [--method <text>]` | The AS3 classes, traits and method bodies, disassembled; `--method` keeps only names containing the text. |
| `verify --game <id>` | Links every class and verifies every method without running anything, and lists what fails. |
| `play --game <id> --frames N [--input "..."]` | Runs the game natively in bench mode and prints its `trace` output, script errors and the display tree at the end. |

`play` input is a `;`-separated list of `frame:op:args`, applied before that frame: `m:x,y` (move, stage pixels), `d` (down), `u` (up), `c:x,y` (click at), `k:code` (key press), `kd:code` / `ku:code` (key down / up), `t:text` (type). Other options: `--depth N` for the display tree, `--url` for the movie's URL, `--seed <file>` for a save, and `--profile` for AS3 method timings. Assets the game loads are read from `corpus/net/<id>/` by file name.

```sh
cargo run --release -p flint-census -- play --game riddleschool --frames 600 --input "120:c:400,300;300:k:32"
```

In the browser, a `--profiling` build keeps Rust function names in the browser's performance profiler. Panics in the engine are written to the console prefixed with `flint:`.

## Conventions

- Bad input is an `Err`, never a panic, from the parser up. A game must not be able to crash the player.
- Every SWF feature a hosted game uses is in scope, and features none of them use are not. When adding support for something, check the census for who uses it, and rerun `coverage` after.
- Ruffle may be read as a reference for how Flash behaves. Code adapted from it keeps its notice at the top of the file and gets a line in `NOTICE`.
- Each module starts with a `//!` comment saying what it holds; keep it accurate when the module changes.
- Commit messages follow Conventional Commits with a scope: `feat(avm2): …`, `fix(render): …`, `chore(web): …`.

## Releasing

`tools/release.sh` builds both engines and the loader, enforces the size gates, and stages a release in a checkout of the `55gms/assets` repository, from which the site loads Flint through jsDelivr:

1. Set `export const version` in `loader/flint.js` to the new version.
2. Run it, with the assets checkout next to this repository (or point `ASSETS_DIR` at it):

   ```sh
   ./tools/release.sh 1.0.1
   ```

   It writes `lib/flint/<version>/` in that checkout: `flint.js`, `flint-full.js`, `flint.wasm`, `flint-avm1.js`, `flint-avm1.wasm`, `fonts/`, `LICENSE` and `NOTICE`. It never commits or pushes.
3. Review the files, then commit and push them in the assets repository; the script prints the commands.

The same folder can be served from anywhere ([embedding.md](embedding.md)).
