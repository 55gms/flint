# flint-core

The player: everything between the parser and the renderer. It never touches the browser. Bytes go in through `push_bytes`, time through `tick`, input through the event methods, and each frame comes out of `render` as a `CommandList` that a `RenderBackend` draws. What needs the outside world (fonts, URL loads, links, `fscommand`, errors, `trace`) comes out of `take_requests`.

Features: `avm1` (default) and `avm2`, which adds ActionScript 3.

| Module | Contents |
| --- | --- |
| `lib.rs` | `Player`, `PlayerConfig`, `Request` |
| `library.rs` | The character library: definition tags turned into owned definitions |
| `timeline.rs` | Precomputed timelines: the display list of any frame by lookup |
| `display.rs` | The display tree, an arena with generational ids |
| `frame.rs` | The AVM1 frame cycle: timelines, gotos, instantiation, script order |
| `events.rs`, `hit.rs` | Mouse and keyboard input, picking, buttons; hit tests on the original curves |
| `text.rs`, `fields.rs` | Text fields: formats, the HTML subset, layout, editing, device fonts |
| `paths.rs`, `morph.rs`, `drawing.rs` | Packed shape paths, morph shapes, the drawing API |
| `bitmap.rs` | Lossless bitmap decoding, JPEG fix-ups, JPEG3 alpha |
| `audio.rs` | Event and stream sounds, transforms and timing |
| `storage.rs` | SharedObject storage, in Ruffle's web format |
| `avm.rs` | The AVM1 host |
| `avm2/` | The AS3 host and the display-side `flash.*` classes; their declarations are in `avm2/decls.txt` |
| `render.rs` | `CommandList` and the `RenderBackend` trait |
| `rng.rs` | Bench-mode random numbers, matching the Ruffle build on the bench |
| `sheet.rs` | Library contact sheets |
| `features.rs` | The list of every implemented feature, for `flint-census coverage` |
