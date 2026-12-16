<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="media/logo-lockup-dark.png">
    <img src="media/logo-lockup-light.png" alt="Flint" width="420">
  </picture>
</p>

# Flint

Flint is a Flash player written from scratch in Rust and compiled to WebAssembly. It runs SWF files in the browser, covering both ActionScript 1/2 (AVM1) and ActionScript 3 (AVM2), and draws with WebGL2.

It was built for the [55GMS](https://55gms.com) games site to replace the two third-party players its Flash games ran on, Ruffle and WAFlash. Its targets are set by that catalogue: every one of the site's 62 Flash games has to run correctly, be no slower or heavier than the player it replaces (measured on a throttled Chromebook profile as well as a normal one), and keep the saves players already have.

## Status

All 62 hosted games (47 AVM1, 15 AVM2) run on Flint, and every SWF feature they use is implemented ([`census/COVERAGE.md`](census/COVERAGE.md)). Flint is not a general Flash player: features no hosted game uses, such as video, RTMP, camera and microphone, are left out.

## How it fits together

```
SWF bytes ──► flint-swf ──► flint-core ──────────► CommandList ──► flint-render ──► WebGL2
 (streamed)   parse tags    display tree, frames      per frame       tessellate,
                            │          │                              masks, filters
                       flint-avm1  flint-avm2
                       AS1/AS2     AS3
```

`flint-web` wraps all of this in a `FlintPlayer` class for the browser, and `loader/flint.js` is the script pages load: it reads the start of the SWF to choose between the AVM1-only engine and the full one, compiles that engine while the movie downloads, and mounts the player with its loading bar, menu and error screens. See [docs/architecture.md](docs/architecture.md).

| Crate | What it does |
| --- | --- |
| [`flint-swf`](crates/flint-swf) | Streaming SWF parser: header, zlib/LZMA, every tag, AVM1 actions, ABC bytecode |
| [`flint-heap`](crates/flint-heap) | Script heap shared by both VMs: object arena, mark-sweep collector, interned names, hidden classes |
| [`flint-avm1`](crates/flint-avm1) | ActionScript 1/2 virtual machine and its built-in objects |
| [`flint-avm2`](crates/flint-avm2) | ActionScript 3 virtual machine: linker, verifier, typed register IR, interpreter, core classes |
| [`flint-audio`](crates/flint-audio) | Sound formats and codecs (PCM, ADPCM, Nellymoser), timeline streams |
| [`flint-core`](crates/flint-core) | Character library, display tree, timelines, frame loop, text, input, the `flash.*` display classes |
| [`flint-render`](crates/flint-render) | WebGL2 renderer: tessellation, bitmaps, masks, blend modes, filters |
| [`flint-web`](crates/flint-web) | The browser player: canvas, input, audio, fetch, storage |
| [`flint-census`](tools/flint-census) | Developer CLI: corpus census, parser checks, disassemblers, native runs |

## Quick start

You need Rust (stable, installed through `rustup`; `rust-toolchain.toml` adds the `wasm32-unknown-unknown` target), [`wasm-pack`](https://rustwasm.github.io/wasm-pack/) and Node 22.

```sh
# Build the full (AVM1 + AVM2) engine into web/pkg
wasm-pack build crates/flint-web --target web --release --out-dir ../../web/pkg -- --features avm2

# Serve the repo and open the dev viewer
node tools/bench/serve.mjs            # http://localhost:8787/web/dev.html
```

The dev viewer plays the games in `corpus/`, which you fetch with `tools/fetch-corpus.mjs`. To play any other SWF, or to build the release files, see [docs/development.md](docs/development.md).

## Embedding

A release is a folder of static files: `flint.js`, two engines (`flint.wasm` with `flint-full.js`, and `flint-avm1.wasm` with `flint-avm1.js`) and `fonts/`. Serve it anywhere and mount a player into an element:

```html
<div id="game" style="width: 800px; height: 600px"></div>
<script type="module">
  import { mount } from "/flint/flint.js";

  const handle = mount(document.getElementById("game"), { swf: "/games/my-game.swf" });
  await handle.ready; // resolves when the first frame is drawn
</script>
```

Options, the handle, events, FlashVars and saves are in [docs/embedding.md](docs/embedding.md).

## Documentation

| Document | Covers |
| --- | --- |
| [docs/architecture.md](docs/architecture.md) | How a SWF goes from bytes to pixels, and the design choices behind it |
| [docs/embedding.md](docs/embedding.md) | Putting Flint on a page: `mount` options, events, FlashVars, links, saves |
| [docs/development.md](docs/development.md) | Building, the dev viewer, the corpus and census, debugging tools, releasing |
| [docs/testing.md](docs/testing.md) | The bench: frame captures against Ruffle/WAFlash, recorded playthroughs, performance runs |
| [loader/WAFLASH-SAVES.md](loader/WAFLASH-SAVES.md) | How WAFlash stores saves and how Flint imports them |
| [census/CENSUS.md](census/CENSUS.md) | Every SWF feature the hosted games use, and which games use it |
| [census/COVERAGE.md](census/COVERAGE.md) | That list checked against what Flint implements |
| [crates/flint-avm2/COVERAGE.md](crates/flint-avm2/COVERAGE.md) | The AS3 classes and members the games name |
| [bench/RENDER-ISSUES.md](bench/RENDER-ISSUES.md) | Rendering differences found by the library contact sheets |
| [media/README.md](media/README.md) | The logo, banner, social preview and favicons, and the brand colours |

## License

Flint is licensed under the [GNU Affero General Public License v3.0 only](LICENSE). Ruffle's source was read as a reference; the few files adapted from Ruffle's projects keep their original notices, listed in [NOTICE](NOTICE). The bundled Noto fonts are under the [SIL Open Font License](assets/fonts/OFL.txt).
