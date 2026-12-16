# Flint as a general Flash player with a Ruffle-compatible drop-in

Date: 2026-12-15. Status: draft for the owner's approval.

## Intent

Flint today is built for 55GMS: it runs the site's 62 Flash games, and only the SWF features they use are implemented. The owner wants Flint to be a general Flash player that runs **any SWF from any site**, and that any page built for Ruffle can switch to with no other changes: replace the `ruffle.js` the page loads with Flint's file, and the page just works. Flint must also be **faster than Ruffle**.

The existing Flint (the `mount()` API in `flint.js` and its behaviour on the 55GMS games) stays as it is.

## Goals

1. **Ruffle-compatible drop-in.** A Flint build of `ruffle.js` that copies Ruffle's public web API closely enough that pages written for Ruffle work unchanged.
2. **General coverage.** Flint runs SWFs from across the web, not just the 55GMS catalogue: AS1/2 and AS3, with the features those SWFs use, video included.
3. **Faster than Ruffle**, measured on the wider corpus, not just the 55GMS games.

## Non-goals

- Falling back to Ruffle. **Flint only (owner's decision, option B):** no Ruffle code ships in the bundle. A SWF that needs a missing feature shows Flint's error screen until the feature exists.
- Ruffle's browser extension, desktop app and its self-hosted "Ruffle" branding/UI. Only the web API is copied; the player shows Flint's own shell.
- RTMP/Flash Media Server streaming (there are no servers left to talk to), AIR-only APIs, and the Flash Player settings dialogs.

## Anti-goals (failure even if it technically works)

- Any regression on the 62 55GMS games: correctness, saves, first-frame time, 1%-low FPS or memory. The 55GMS launch gate keeps applying unchanged.
- Making the 55GMS pages pay for generality: bigger downloads or slower starts for games that use no new feature.
- Breaking existing `mount()` callers or their options, events or save keys.

## Constraints

- Rust → WebAssembly, WebGL2, as now. AGPL-3.0. Ruffle's source may be read as a reference only; Flint is not a Ruffle fork (standing owner decision). Adapted files keep their notices in `NOTICE`.
- The loader is size-budgeted (15 KB brotli for `flint.js`, checked in `loader/build.mjs`).
- Browsers have no raw TCP: `Socket`/`XMLSocket` can only go through a WebSocket proxy, as in Ruffle (`socketProxy`).

## Approaches considered

| | Approach | Trade-off |
| --- | --- | --- |
| A | Flint first, hand unsupported SWFs to the real Ruffle | Every page works on day one; ships Ruffle |
| **B** | **Flint only** | **Clean, one engine; unsupported SWFs show an error until covered. Picked by the owner.** |
| C | Both, with a switch | Most flexible, carries both costs |

## The work, in order

This is three projects. They run in this order, each with its own plan.

### 1. Ruffle-compatible drop-in (`ruffle.js`)

A new loader entry point, `loader/ruffle-compat.js`, built to `dist/ruffle.js` alongside `dist/flint.js` in the same release folder. It uses the same engines, fonts and shell as `mount()`; `flint.js` is untouched.

It copies Ruffle 0.8's public web API (the version in `tools/bench/node_modules/@ruffle-rs/ruffle` is the reference):

- **Globals.** `window.RufflePlayer` with `config`, `newest()`, `sources`, `invoked`, `version`; `newest().createPlayer()` returns a player element. Respects a page setting `window.RufflePlayer.config` before or after the script loads.
- **Elements.** `<ruffle-player>`, `<ruffle-object>` and `<ruffle-embed>` as custom elements, so page CSS that targets them keeps working.
- **Polyfill.** On load and through a `MutationObserver`, replaces Flash `<object>` and `<embed>` elements (by type, classid or `.swf` src) as Ruffle does, carrying over `width`/`height`, `flashvars`, `<param>`s, `allowScriptAccess`, `wmode`, `bgcolor`, `base`, `quality`, `scale`, `salign`, `menu`. Honours `config.polyfills = false`.
- **Player API.** `load(url | { url, parameters, ...config } | { data })` returning a promise, `play()`, `pause()`, `isPlaying`, `volume`, `readyState`, `metadata`, `loadedmetadata`/`loadeddata` events, `fullscreenEnabled`/`isFullscreen`/`enterFullscreen()`/`exitFullscreen()`, `onFSCommand`, `traceObserver`, `config`, `suspend()`/`resume()`, and the newer `player.ruffle()` API object. ExternalInterface callbacks registered by the movie appear as methods on the element, as in Flash and Ruffle.
- **Config keys.** Every Ruffle config key is accepted. Keys that map onto Flint (`autoplay`, `unmuteOverlay`, `letterbox`, `backgroundColor`, `scale`, `quality`, `salign`, `forceScale`, `frameRate`, `base`, `menu`/`contextMenu`, `allowScriptAccess`, `allowNetworking`, `openUrlMode`, `maxExecutionDuration`, `parameters`, `publicPath`, `upgradeToHttps`, `socketProxy`, `fontSources`/`defaultFonts`, `urlRewriteRules`, `logLevel`, `splashScreen`/`preloader`, `allowFullscreen`) take effect; the rest are accepted and ignored.
- **Saves.** Same `localStorage` keys as Ruffle already (no change), so a site switching over keeps its players' saves.

Done when the 55GMS pages that use Ruffle today (bare `<embed>` + `ruffle.js`, `RufflePlayer.config`, `newest().createPlayer().load(...)`, `ruffle-embed` CSS) run with only the script swapped, and a set of small test pages covering each API piece behaves as it does with Ruffle.

### 2. General coverage

Driven by a **wide corpus**: a few thousand SWFs from across the web, census-scanned with the existing `flint-census` to rank missing features by how many SWFs need them. The work then goes down that list. Expected large items, roughly by likely reach:

- the rest of the AS3 class library and AVM1 built-ins, filled in member by member from the census;
- video: `DefineVideoStream`/`VideoFrame`, FLV, `NetConnection(null)`/`NetStream` progressive playback; Sorenson H.263 and VP6 (with alpha) decoded in Rust, H.264 through the browser's WebCodecs;
- audio: MP3 and AAC in every path (event, stream, `Sound.load`, NetStream);
- `ExternalInterface` both ways, `LocalConnection` between players on a page;
- `Socket`/`XMLSocket` through a WebSocket proxy;
- the Flash Text Engine (`flash.text.engine`) and TLF;
- `flash.display3D` (Stage3D): AGAL translated to GLSL on WebGL2;
- `Camera`/`Microphone` via `getUserMedia`, last.

To protect the 55GMS pages, new heavy subsystems (video decoders, Stage3D, the text engine) go into the engine only when the SWF needs them. The loader already sniffs the SWF to pick an engine; it extends that to a third, "extended" engine (or lazily loaded modules) so the AVM1-only and full engines stay their current size.

Done for a feature when the corpus SWFs that need it pass the bench's checks against Ruffle.

### 3. Faster than Ruffle

The existing bench (Playwright, throttled Chromebook profile and normal, Ruffle as the reference) runs over a sample of the wide corpus as well as the 55GMS games. Per SWF that both players run: Flint's first-frame time, 1%-low FPS and memory must be no worse than Ruffle's. Results recorded under `bench/out/`, as now.

## Decided

- Flint only, no Ruffle fallback (owner).
- Scope is any SWF from any site (owner).
- `mount()`/`flint.js` stay as they are (owner).

## My calls (correct me)

- Order: drop-in first, then coverage, then the speed proof on the wider corpus. The drop-in is useful immediately for 55GMS and gives the wide corpus a way in.
- Ruffle 0.8.0 (the version already in the repo) is the API reference.
- The player shows Flint's shell (loading bar, menu, errors), not a copy of Ruffle's UI.
- I assemble the wide corpus myself from public Flash archives, kept outside the repo like `corpus/` is now.
- Heavy new features go in a separate engine build so the 55GMS games don't download them.

## Left to the builder

- Exact build layout of the third engine vs. lazily loaded wasm modules.
- Which video decoders are written from scratch versus adapted (license permitting, with notices).
- The corpus sampling method and size for the speed bench.
