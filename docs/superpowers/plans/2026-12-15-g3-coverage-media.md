# G3: Coverage wave 1, media and networking Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Flint plays video (timeline and FLV), every Flash audio path including loaded MP3 and AAC, and talks over sockets and LocalConnection, so the wide-corpus SWFs that need these run.

**Architecture:** A new crate, `flint-video`, holds the codecs written in Rust (Sorenson H.263, VP6/VP6A, Screen Video 1 and 2) behind one decoder trait; H.264 and AAC go to the browser's WebCodecs through flint-web. Decoded frames become bitmaps through the existing `RenderBackend::register_bitmap`/update path. Video, NetStream and Stage-video-adjacent classes sit behind the `extended` feature from G2 Task 5, so only `flint-ext.wasm` grows. Sockets go through a WebSocket proxy, as in Ruffle (`socketProxy` config).

**Tech Stack:** Rust (new crate `flint-video`), web-sys WebCodecs (`VideoDecoder`, `AudioDecoder`, `EncodedVideoChunk`, `VideoFrame`), WebSocket, BroadcastChannel.

**Spec:** `docs/superpowers/specs/2026-12-15-general-player-ruffle-compat-design.md` (section "2. General coverage").

## Global Constraints

- Everything here is in the `extended` feature unless the task says otherwise; the lean engines' size gates do not move.
- Codecs are written for Flint. Ruffle's `h263-rs`/`vp6` and other decoders may be read as references; a file adapted from one keeps its notice and is listed in `NOTICE` (MIT/Apache sources only).
- A task is done when the wide-corpus SWFs that `census-wide/GAPS.md` lists for its features pass `smoke.mjs` and, for those with a picture, a capture compare against Ruffle at tolerance 5 (video decoders may round differently).
- Task order may have been changed by G2 Task 6; follow the order in this file.
- No unit tests; bench only. Heavy runs on `ssh mac-studio`. Semantic commits, no Claude co-author trailer.

## Review Focus

1. A video whose frames arrive faster than they decode (H.264 through WebCodecs is asynchronous): frames are dropped to keep time, never queued without bound; memory stays flat over a 5-minute FLV. Pinned in Task 4.
2. Seeking an FLV that has no `keyframes` metadata: seek lands on the nearest earlier keyframe found by scanning, and `NetStream.Seek.Notify` fires. Pinned in Task 2.
3. A socket to a host the `socketProxy` list does not name: the movie gets `IOErrorEvent`/`onConnect(false)`, nothing is sent anywhere. Pinned in Task 6.
4. VP6 with alpha (VP6A, codec 5) over a coloured background: edges blend, no black fringe. Pinned in Task 3.
5. A `Sound.load`ed MP3 played while still downloading (`isStreaming` true): it starts before the download ends and `onSoundComplete`/`Event.COMPLETE` fire once. Pinned in Task 5.

---

### Task 1: Video display object and the decoder trait

**Files:**
- Create: `crates/flint-video/` (`Cargo.toml`, `src/lib.rs`)
- Modify: `crates/flint-core/` (character `Video`, timeline `DefineVideoStream`/`VideoFrame`, AVM1 `Video` (`attachVideo`, `clear`, `smoothing`, `deblocking`, `width`, `height`), AS3 `flash.media.Video`), `EXTENDED_TAGS`/`EXTENDED_CLASSES`

**Interfaces:**
- Produces in `flint-video`:
  ```rust
  pub enum Codec { H263, ScreenVideo, Vp6, Vp6Alpha, ScreenVideo2, H264 }
  pub struct Frame { pub width: u32, pub height: u32, pub rgba: Vec<u8> }
  pub enum Decoded { Frame(Frame), Pending, Skipped }
  pub trait VideoDecoder {
      fn decode(&mut self, data: &[u8], keyframe: bool) -> Result<Decoded, String>;
      /// For asynchronous decoders: a frame finished since the last call.
      fn poll(&mut self) -> Option<Frame> { None }
  }
  pub fn decoder_for(codec: Codec, ext: &mut dyn ExternalDecoders) -> Option<Box<dyn VideoDecoder>>;
  pub trait ExternalDecoders { fn h264(&mut self, avc_config: &[u8]) -> Option<Box<dyn VideoDecoder>>; }
  ```
- Timeline video: `VideoFrame` tags decode in frame order; seeking the timeline backwards re-decodes from the last keyframe at or before the target. Display uses the stream's declared size, scaled like a bitmap with `smoothing`.

- [ ] **Step 1: Implement the crate skeleton, the `Video` character and its classes** with no codec yet (frames draw nothing). `DefineVideoStream`, `VideoFrame`, `flash.media.Video` and `flash.net.NetStream` join `EXTENDED_TAGS`/`EXTENDED_CLASSES`.
- [ ] **Step 2: Build all three engines and check sizes** — `node tools/size.mjs && node tools/size.mjs --avm1 && node tools/size.mjs --ext`. Expected: lean unchanged.
- [ ] **Step 3: Commit** — `feat(video): Video display object and decoder interface`

### Task 2: FLV and NetStream

**Files:**
- Create: `crates/flint-video/src/flv.rs`
- Modify: flint-core AVM1 `NetConnection`, `NetStream`; AS3 `flash.net.NetConnection`, `flash.net.NetStream`, `flash.events.NetStatusEvent`; flint-web streaming fetch

**Interfaces:**
- `flv.rs`: `pub struct FlvReader` fed incrementally (`push(&[u8])`), yielding `FlvTag::{ Audio { ts_ms, data }, Video { ts_ms, data, keyframe }, Script { name, value: Amf0 } }`.
- `NetConnection.connect(null)` only (progressive); any other URL fails with `NetConnection.Connect.Failed` (RTMP is out of scope). `NetStream`: `play(url)`, `pause()`, `resume()`, `togglePause()`, `seek(seconds)`, `close()`, `time`, `bytesLoaded`, `bytesTotal`, `bufferLength`, `bufferTime`, `client`/`onMetaData`/`onCuePoint`/`onStatus`, status codes `NetStream.Play.Start`, `Play.Stop`, `Buffer.Full`, `Buffer.Empty`, `Seek.Notify`, `Play.StreamNotFound`. Audio tags go to the audio backend through the codecs flint-audio already has plus MP3/AAC from Task 6.
- Seek without `keyframes` metadata scans back to the nearest keyframe (Review Focus 2).

- [ ] **Step 1: Implement.**
- [ ] **Step 2: Bench the SWFs `GAPS.md` lists for `NetStream`** with `smoke.mjs --game <ids>` and a capture compare at 3000 ms.
- [ ] **Step 3: Commit** — `feat(video): FLV playback through NetConnection and NetStream`

### Task 3: Sorenson H.263, Screen Video, VP6 and VP6A

**Files:**
- Create: `crates/flint-video/src/h263.rs`, `screen.rs`, `vp6/` (`mod.rs`, `huffman.rs`, `idct.rs`, `models.rs`)

**Interfaces:**
- Each implements `VideoDecoder`. H.263: Sorenson's variant (picture start code `0x000084`/`0x000085`, versions 0 and 1, deblocking flag honoured). Screen Video 1: block-based zlib. Screen Video 2: with hybrid palette. VP6: both bool-coder and Huffman paths, filters, golden frames; VP6A decodes the alpha plane as a second stream and multiplies it in.
- YUV→RGBA conversion is one function, `fn yuv420_to_rgba(y, u, v, a: Option<&[u8]>, w, h, out: &mut [u8])`, BT.601, shared by all codecs.

- [ ] **Step 1: H.263 and Screen Video**, bench their SWFs, commit — `feat(video): Sorenson H.263 and Screen Video decoders`
- [ ] **Step 2: VP6 and VP6A**, bench their SWFs (including a VP6A one over a coloured background, Review Focus 4), commit — `feat(video): VP6 and VP6A decoders`

### Task 4: H.264 through WebCodecs

**Files:**
- Modify: `crates/flint-web/` (new `video.rs`; web-sys features `VideoDecoder`, `VideoDecoderConfig`, `EncodedVideoChunk`, `EncodedVideoChunkInit`, `VideoFrame`, `VideoFrameCopyToOptions`)
- Modify: flint-core MP4/F4V demux in `crates/flint-video/src/mp4.rs` (NetStream plays `.mp4`/`.f4v`/`.m4v` as well as FLV)

**Interfaces:**
- flint-web implements `ExternalDecoders::h264` with a `VideoDecoder` configured from the AVC decoder configuration record (`codec: "avc1.PPCCLL"` from its profile bytes). `decode` queues an `EncodedVideoChunk` and returns `Decoded::Pending`; finished frames are copied to RGBA in the output callback and handed back through `poll`. If `decodeQueueSize` exceeds 8, non-key chunks are dropped until the next keyframe (Review Focus 1).
- A browser without `VideoDecoder` reports `unsupported-feature` `"H.264 video (this browser has no WebCodecs)"`.

- [ ] **Step 1: Implement**, bench the H.264 SWFs plus a 5-minute FLV with memory sampled by `perf.mjs` (flat within 10%), commit — `feat(video): H.264 through WebCodecs`

### Task 5: Audio, MP3 and AAC everywhere

**Files:**
- Modify: `crates/flint-audio/src/decode.rs`, `stream.rs`; `crates/flint-web/src/audio.rs`; AVM1 `Sound.loadSound`, `Sound.id3`, `Sound.duration`, `Sound.position`, `Sound.getBytesLoaded/Total`; AS3 `flash.media.Sound.load`, `Sound.extract`, `SoundChannel.position`, `Event.ID3`, `SampleDataEvent` (dynamic sound)

**Interfaces:**
- MP3 stays decoded by the page (`decodeAudioData`) for event sounds, as now; streamed and loaded MP3 is decoded in Rust by a new `crates/flint-audio/src/mp3.rs` (frame-by-frame, so playback starts before the download ends; Review Focus 5) — `pub struct Mp3Decoder { pub fn push(&mut self, bytes: &[u8]); pub fn next_frame(&mut self) -> Option<Pcm> }`.
- AAC (NetStream/MP4 only) goes to WebCodecs `AudioDecoder` in flint-web.
- `SampleDataEvent`: the audio backend asks the movie for 2048–8192 samples when its buffer runs low; the movie's handler writes floats into `event.data`.
- These live in both lean and extended engines only if `GAPS.md` shows lean-engine games need them; otherwise behind `extended`. Record the choice in the commit message.

- [ ] **Step 1: Implement**, bench the loaded-sound SWFs, commit — `feat(audio): streamed MP3, AAC and dynamic sound`

### Task 6: Sockets

**Files:**
- Modify: AVM1 `XMLSocket`; AS3 `flash.net.Socket`, `flash.net.XMLSocket`; flint-web `socket.rs`; `loader/flint.js` option `socketProxy`; `loader/compat/config.js` (pass through)

**Interfaces:**
- `socketProxy: Array<{ host: string, port: number, proxyUrl: string }>` (Ruffle's shape). A connect to `host:port` opens a WebSocket to the matching `proxyUrl` and moves raw bytes both ways (binary frames). No match: immediate failure (Review Focus 3). XMLSocket frames messages on `\0` as Flash does.

- [ ] **Step 1: Implement**, test with a local proxy (`tools/bench/socket-echo.mjs`, a WebSocket echo server added here) and a compat page `socket.html` against Ruffle, commit — `feat(net): sockets through a WebSocket proxy`

### Task 7: LocalConnection

**Files:**
- Modify: AVM1 `LocalConnection`; AS3 `flash.net.LocalConnection`; flint-web `local_connection.rs`

**Interfaces:**
- Connections are named per Flash rules (domain prefix unless the name starts with `_`). Players on the same page use one in-page registry (a JS `Map` on `window.__flintLocalConnections`); players in other tabs of the same origin use `BroadcastChannel("flint-lc")`. `send` delivers asynchronously, on the receiver's next frame; `allowDomain`/`allowInsecureDomain` are honoured; `onStatus` reports `status`/`error`.

- [ ] **Step 1: Implement**, check with a two-player compat page `local-connection.html` against Ruffle, commit — `feat(net): LocalConnection between players`

### Task 8: Wave check

- [ ] **Step 1: Re-run the smoke bench and gaps**

Run (mac-studio): `node tools/bench/smoke.mjs --manifest corpus-wide/manifest.json --player flint --jobs 3 && node tools/bench/smoke.mjs --report && cargo run --release -p flint-census -- gaps --census census-wide/census.json --out census-wide/GAPS.md`, then the 55GMS capture compare and `node tools/bench/compat.mjs`.
Expected: the "only Ruffle runs" count drops by the SWFs these features unblock; 55GMS compare and compat unchanged.

- [ ] **Step 2: Commit** — `chore(bench): wide-corpus results after the media wave`
