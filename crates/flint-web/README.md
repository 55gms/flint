# flint-web

Flint in the browser: the `FlintPlayer` class, built to WebAssembly with `wasm-bindgen`. It owns a canvas, a WebGL2 context, a `requestAnimationFrame` loop and a WebAudio graph.

Most pages should not use it directly: `loader/flint.js` picks the right build, streams the SWF and adds the shell. See [docs/embedding.md](../../docs/embedding.md) for both.

| Module | Contents |
| --- | --- |
| `lib.rs` | `FlintPlayer`: construction, the frame loop, requests from the movie |
| `handle.rs` | Loader hooks: byte streaming from JS, audio gesture state, FlashVars, link rewrites, SharedObject keys |
| `input.rs` | Pointer and keyboard events to stage input; a hidden textarea for text entry |
| `audio.rs` | WebAudio output; MP3 through `decodeAudioData` |
| `images.rs` | Bitmap decoding with `createImageBitmap` |
| `fetch.rs` | Streaming fetch, without the site's cookies |
| `storage.rs` | SharedObjects in `localStorage`, under Ruffle's keys |

Features: `avm2` adds ActionScript 3 (the full engine); `profiler` adds the AS3 method profiler. Build commands are in [docs/development.md](../../docs/development.md#building).
