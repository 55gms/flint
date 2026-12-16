# Architecture

This is how a SWF goes from bytes on the network to pixels on a canvas, and why the pieces are shaped the way they are. Each crate also documents itself in its `lib.rs` and in a comment at the top of every module.

## The pipeline

```
                    ┌──────────────── flint-web (browser) ────────────────┐
 network ─► fetch ─►│ push_bytes ─► flint-swf ─► flint-core ─► CommandList │─► flint-render ─► WebGL2
                    │                              │    ▲                     │
                    │                  flint-avm1 ◄┤    │ Requests            │
                    │                  flint-avm2 ◄┘    └─► fonts, loads,     │
                    │                                       links, events     │
                    └─────────────────────────────────────────────────────────┘
```

1. **Streaming parse.** `flint-swf`'s `stream.rs` takes chunks of any size as they arrive, inflates zlib (`CWS`) or LZMA (`ZWS`) on the way, and yields raw tag records. `tag.rs` turns each record into a typed `Tag`. Bad input is always an `Err`, never a panic; `flint-census check` holds the parser to that on every corpus SWF, cut at random points and with flipped bytes.
2. **Library and timelines.** `flint-core` turns definition tags into owned definitions in its character library (`library.rs`) and builds each timeline as a table of spans per depth (`timeline.rs`), so the display list of any frame is a lookup rather than a replay of every frame before it. Playback starts as soon as frame 1 has arrived; later frames keep streaming in.
3. **The frame loop.** `Player::tick` advances time and runs as many frames as are due. Each frame moves timelines on, places and removes children, runs scripts and handles input in Flash's order (`frame.rs` for AVM1, `avm2/frame.rs` for AS3). The display tree is an arena of nodes with generational ids (`display.rs`).
4. **Scripts.** AVM1 and AVM2 are separate crates that know nothing about the display tree. They reach it through a host trait that `flint-core` implements (`avm.rs` for AVM1, `avm2/` for AS3). Both store objects on `flint-heap`.
5. **Drawing.** `Player::render` walks the tree and emits a `CommandList`: draw this shape with this matrix and colour transform, push this mask, open a layer for this filter. `flint-core` never touches the browser. `flint-render` implements the `RenderBackend` trait on WebGL2 through `glow`.
6. **Requests.** Anything that needs the outside world comes back out of the core as a `Request`: fetch a device font, load a URL for a script or a `Loader`, navigate, raise an `fscommand`, report an error or a `trace`. `flint-web` carries them out and feeds results back in (`add_device_font`, `load_done`). This keeps the core runnable natively; `flint-census play` runs whole games in a terminal.

## Crates

### flint-swf

The SWF 19 format: header, every tag the corpus uses, AVM1 action records (`avm1.rs`) and ABC files, the bytecode inside `DoABC` (`abc/`). Bitmap, sound and video payloads stay as borrowed slices; decoding them is the job of later stages.

### flint-heap

The object store both VMs share: an arena addressed by `ObjRef`, a mark-sweep collector, interned names (`Atom`, each with a case-folded twin for SWF 6 and older, where names ignore case), and hidden-class shapes. Objects that get the same properties in the same order share a shape that maps each name to a slot, so property access by a known name is an index, not a hash lookup.

### flint-avm1

ActionScript 1 and 2. An action block is compiled once into instructions (`compile.rs`): the constant pool resolved, jumps turned into instruction indices, and an inline-cache slot on each property read by a constant name. The interpreter (`interp.rs`) runs on an explicit frame stack, so a script calling a script never recurses in Rust, and it enforces Flash's timeout and recursion limits. `builtins/` holds the global classes (`MovieClip`, `Sound`, `XML`, `SharedObject`, …).

### flint-avm2

ActionScript 3. Classes are linked lazily (`link.rs`), the first time something needs them. Each method goes through a verifier (`verify.rs`, `lower.rs`) that works out the type of every local and stack slot, then compiles to a register IR (`ir.rs`) where `int`, `Number` and `Boolean` are unboxed and typed slot access is a direct index. Untyped code falls back to lookup by name. Native classes are declared in a small text format and bound to Rust functions by name (`natives.rs`); this crate holds the ones that need no display list (`Array`, `Vector`, `ByteArray`, `XML`, `RegExp`, `JSON`, …), and `flint-core` adds the rest (`flash.display`, `flash.events`, `flash.net`, …) as further packs, with their declarations in `crates/flint-core/src/avm2/decls.txt`.

No part of the AS3 standard library is written in ActionScript and interpreted at start-up.

### flint-audio

SWF sound formats and the codecs decoded in Rust: uncompressed PCM, ADPCM and Nellymoser. MP3, the most common format in the corpus, goes to the browser's `decodeAudioData`. `stream.rs` joins a timeline's per-frame `SoundStreamBlock`s into one sound and remembers where each frame starts in it. The player keeps all timing state (what plays, where it is, when it ends) on its own clock, so scripts see the same results with or without an audio backend.

### flint-core

Everything between the parser and the renderer: the character library, the display tree, timelines, the frame cycle, buttons and mouse picking (`events.rs`, hit tests on the original curves in `hit.rs`), text fields with layout and editing (`text.rs`, `fields.rs`), morph shapes, the drawing API, bitmaps, sound timing, SharedObject storage, and both VM hosts.

Some design choices worth knowing:

- **Packed paths** (`paths.rs`). A movie can hold a million edges, nearly all of them never drawn in a session, so shape paths are kept as variable-length differences, about as small as in the file, and unpacked only to be read.
- **Device fonts.** Text set in a system font (Arial, Verdana, Times, …) is drawn with bundled Noto subsets from `assets/fonts/`. The first frame waits for the fonts it needs.
- **Bench mode** (`bench: true`). Random numbers come from the same generator and seed the Ruffle build on the bench uses (`rng.rs`), and `getTimer`/`Date` advance exactly one frame per frame, so two players given the same input do the same thing. See [testing.md](testing.md).
- **Feature registry** (`features.rs`). Every tag, action, opcode and native class the engine implements is listed from the dispatchers themselves, so `flint-census coverage` can check the census against it without a hand-kept list.

### flint-render

WebGL2 only; there is no fallback renderer. Shapes are tessellated with `lyon` once per scale bucket and kept on the GPU (`tess.rs`). Masks use the stencil buffer (`mask.rs`). Blend modes that GL blend equations can express are done that way; the rest (Difference, Overlay, HardLight, …) read a copy of the target (`blend.rs`). Filters are shader passes between render targets at device resolution (`filters.rs`, `shaders/`). `cacheAsBitmap` and filtered subtrees are cached as layers (`cache.rs`). `BitmapData.draw` is deferred until something needs the pixels (`later.rs`), because games paint whole sets of pictures when a level starts and drawing them on the spot is a visible freeze.

### flint-web

The browser player, built as a `cdylib` with `wasm-bindgen`. `FlintPlayer` owns a canvas, a WebGL2 context, a `requestAnimationFrame` loop and a WebAudio graph. It turns DOM pointer and keyboard events into stage input (`input.rs`), hands JPEG (and PNG or GIF) bitmap data to the browser's image decoders (`images.rs`), streams fetches (`fetch.rs`), and stores SharedObjects in `localStorage` (`storage.rs`). Requests a movie makes go out without the site's cookies, and `http:` requests are upgraded on `https:` pages.

## Two engines and the loader

`flint-web` builds in two flavours from the same source:

| File | Features | Brotli budget | Used for |
| --- | --- | --- | --- |
| `flint-avm1.wasm` | `avm1` only | 0.8 MB | SWFs without the AS3 flag |
| `flint.wasm` | `avm1` + `avm2` | 1.5 MB | AS3 SWFs, and the fallback |

`loader/flint.js` (15 KB brotli budget) starts the SWF download, reads its first bytes (inflating a `CWS` prefix with `DecompressionStream` if needed) and checks the `FileAttributes` AS3 flag to pick an engine. The engine is fetched and compiled with `WebAssembly.compileStreaming` while the rest of the movie is still downloading, and the bytes already read are handed to the player through `begin_load` / `push_bytes` / `finish_load`, so the SWF is never fetched twice. If a download fails part way, Try again resumes it with a `Range` request.

The loader also mounts the shell (`shell.js`, `shell.css`): the loading screen (the Flint mark fills as the movie downloads and its spark strikes when it is in, with MB and speed under it), the click-to-start-audio pill, the right-click menu (quality, mute, fullscreen, About), the error screens, and a key guard that stops arrow keys and Space from scrolling the page. On first run for a game it imports any existing WAFlash save ([`loader/WAFLASH-SAVES.md`](../loader/WAFLASH-SAVES.md)).

## Saves

SharedObjects are stored in `localStorage` under the same keys and in the same encoding as Ruffle's web player: the key is `<host>/<path>/<name>` and the value is the base64 of the `.sol` file. Games that moved from Ruffle to Flint therefore find their saves, as long as the page passes the URL Ruffle was given as `movieUrl` ([embedding.md](embedding.md#saves)). Saves from WAFlash, which stores them in IndexedDB or as JSON byte arrays, are converted once by the loader and never deleted.

## Further reading

- [`census/CENSUS.md`](../census/CENSUS.md): what the hosted games use, which set the scope.
- [`census/COVERAGE.md`](../census/COVERAGE.md) and [`crates/flint-avm2/COVERAGE.md`](../crates/flint-avm2/COVERAGE.md): what Flint implements against that.
- [`NOTICE`](../NOTICE): code adapted from Ruffle's projects. Many modules note where Ruffle's source served as the reference for a Flash quirk.
