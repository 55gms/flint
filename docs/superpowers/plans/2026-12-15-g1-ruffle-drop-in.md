# G1: Ruffle-compatible drop-in Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Flint build of `ruffle.js` that a page written for Ruffle can load in place of Ruffle's and keep working unchanged, with `flint.js`/`mount()` left as they are.

**Architecture:** The engine gains the host hooks Ruffle's API needs (volume, play state, metadata, scale modes, ExternalInterface, network policy). `mount()` exposes them as new options and handle members. A new classic-script entry, `loader/ruffle-compat.js`, builds to `loader/dist/ruffle.js` and puts Ruffle's public API (`window.RufflePlayer`, `<ruffle-*>` elements, the `<object>`/`<embed>` polyfill) on top of `mount()`. A compat bench runs the same test pages with Ruffle's `ruffle.js` and Flint's and compares what each reports.

**Tech Stack:** Rust → wasm (wasm-bindgen, web-sys), plain ES modules bundled by esbuild, Playwright for the bench.

**Spec:** `docs/superpowers/specs/2026-12-15-general-player-ruffle-compat-design.md` (section "1. Ruffle-compatible drop-in").

## Global Constraints

- Flint only: no Ruffle code in any Flint build. Ruffle's source and `tools/bench/node_modules/@ruffle-rs/ruffle` (0.8.0) are a reference only; Ruffle 0.8.0 is the API being copied.
- `mount()`'s existing options, events, handle members and save keys do not change behaviour. New options default to today's behaviour.
- `loader/dist/flint.js` stays within its 15 KB brotli budget (`loader/build.mjs`).
- No regression on the 62 55GMS games: first frame, 1%-low FPS, memory, saves.
- No unit tests (owner rule). The bench is the agreed exception: checks live in `tools/bench/` and compare with Ruffle.
- Heavy builds and Playwright runs go to `ssh mac-studio` in a temporary folder, deleted afterwards.
- Commits are semantic (`feat:`, `fix:`, `docs:`, `chore:`), one per finished task or sooner, with no Claude co-author trailer.

## Review Focus

1. A page that sets `window.RufflePlayer.config` *after* `ruffle.js` has loaded (or replaces the whole `RufflePlayer` object with `window.RufflePlayer = window.RufflePlayer || {}` before it): the config still applies to players created afterwards. Pinned by compat page `config-late.html`.
2. Two Flash embeds on one page: both play, the engine wasm is fetched and compiled once. Pinned by `two-players.html`.
3. A page with `<base href>` on another origin (the 55GMS pattern): the SWF resolves against `document.baseURI`, but engines and fonts resolve against the URL of `ruffle.js` itself. Pinned by `site-base.html`.
4. Removing a player's element from the DOM stops it: no sound, no rAF loop, WebGL context released. Pinned by `remove.html`.
5. `load()` called twice on one player: the first movie is destroyed and the second plays; the first `load()` promise does not resolve late into the wrong state. Pinned by `reload.html`.

---

### Task 1: Engine host hooks

**Files:**
- Modify: `crates/flint-web/src/lib.rs` (options parsing at `FlintPlayer::new`, new methods)
- Modify: `crates/flint-web/src/audio.rs` (master gain)
- Modify: `crates/flint-web/src/fetch.rs` (URL policy for movie loads)
- Modify: `crates/flint-core/src/lib.rs` (`PlayerConfig`, `Request`)
- Modify: `crates/flint-web/src/handle.rs` (option readers)

**Interfaces:**
- Produces, new `FlintPlayer` constructor options (all optional; absent = today's behaviour):
  - `backgroundColor: string | null` — `"#RRGGBB"`; overrides the SWF's `SetBackgroundColor`.
  - `frameRate: number | null` — overrides the SWF header rate.
  - `maxExecutionDuration: number` — seconds before `script-timeout`; default 15 (the SWF's `ScriptLimits` still wins when present, as now).
  - `upgradeToHttps: boolean` — default `true` (today's behaviour on https pages).
  - `allowNetworking: "all" | "internal" | "none"` — `"none"` blocks all movie loads and navigation; `"internal"` blocks navigation and `navigateToURL` only.
  - `openUrlMode: "allow" | "confirm" | "deny"` — `"confirm"` asks with `window.confirm(url)` before opening.
  - `urlRewriteRules: Array<[string | RegExp, string]>` — applied, first match wins, to every URL the movie fetches or opens, before `links`. A string pattern matches the whole URL exactly; a RegExp is applied with `String.prototype.replace`.
- Produces, new `FlintPlayer` methods:
  - `set_volume(v: f32)` (0..=1, multiplies with mute), `volume() -> f32`
  - `is_playing() -> bool`
  - `metadata() -> JsValue` — `null` before the header is parsed, else `{ width, height, frameRate, numFrames, swfVersion, backgroundColor: "#RRGGBB" | null, isActionScript3, uncompressedLength }`.
- Produces, new canvas events (bubbling, like the existing ones): `flint:metadata` with the `metadata()` object once the header is parsed; `flint:trace` with `{ message }` for every `trace()` (the console line stays).

- [ ] **Step 1: Add the options to `PlayerConfig` and read them in `FlintPlayer::new`** — `background_override: Option<Rgb>`, `frame_rate_override: Option<f32>`, `max_execution_ms: f64`; the network ones (`upgrade_to_https`, `allow_networking`, `open_url_mode`, `url_rewrite`) live in `Inner` in flint-web, since only the web side fetches and navigates.
- [ ] **Step 2: Apply the URL policy** in one function, `fn resolve_movie_url(inner: &Inner, url: &str, kind: UrlKind) -> Option<String>` in `fetch.rs` (`UrlKind::Load | UrlKind::Navigate`): rewrite rules, then `allowNetworking`, then `links` (navigate only), then the https upgrade. `handle_requests` calls it for `Request::Load` and `Request::Navigate`; `None` fails the load the way a 404 does (the movie gets its IO error) or drops the navigation.
- [ ] **Step 3: Add the methods and events.** Master volume is a `GainNode` in `audio.rs` between the mixer and the destination.
- [ ] **Step 4: Build both engines and check the 55GMS games still start**

Run (on mac-studio): `wasm-pack build crates/flint-web --target web --release --out-dir ../../web/pkg -- --features avm2 && wasm-pack build crates/flint-web --target web --release --out-dir ../../web/pkg-avm1 -- --no-default-features && node loader/build.mjs && node tools/bench/capture.mjs --game all --player flint --at 1500 && node tools/bench/compare.mjs --at 1500`
Expected: builds succeed; `bench/out/compare.md` has the same pass list as before this task.

- [ ] **Step 5: Commit** — `feat(web): volume, play state, metadata, trace events and URL policy options`

### Task 2: Stage scale modes and alignment

**Files:**
- Modify: `crates/flint-core/src/lib.rs` (`view_matrix`, `stage_point`, stage size reporting)
- Modify: the AVM1 `Stage` object in `crates/flint-avm1/src/builtins/` and `crates/flint-core/src/avm.rs` glue
- Modify: AS3 `flash.display.Stage` in `crates/flint-core/src/avm2/` (`scaleMode`, `align`, `stageWidth`, `stageHeight`, `Event.RESIZE`)
- Modify: `crates/flint-web/src/lib.rs` (options `scale`, `salign`, `forceScale`)

**Interfaces:**
- Produces in flint-core: `pub enum ScaleMode { ShowAll, NoBorder, ExactFit, NoScale }`, `pub struct StageAlign { left: bool, right: bool, top: bool, bottom: bool }` with `StageAlign::parse(&str)` (Flash rules: letters `T`,`B`,`L`,`R` in any order and case, unknown letters ignored), `Player::set_scale(mode: ScaleMode, align: StageAlign, forced: bool)`.
- Produces `FlintPlayer` options: `scale: "showAll" | "noBorder" | "exactFit" | "noScale"` (case-insensitive, default `showAll`), `salign: string` (default `""` = centred), `forceScale: boolean` (default `false`: scripts may change mode and align; `true`: they read back the forced values and writes are ignored).

- [ ] **Step 1: Make `view_matrix` and `stage_point` follow mode and align.** `showAll` is today's matrix. `noScale` keeps 1 stage pixel = 1 CSS pixel and reports `Stage.width`/`stageWidth` as the viewport's CSS size; the others keep the movie's size.
- [ ] **Step 2: Wire `Stage.scaleMode`/`Stage.align` (AVM1) and `stage.scaleMode`/`stage.align` (AS3)** to `set_scale`, honouring `forced`. In `noScale`, a viewport size change fires AVM1 `Stage.onResize` listeners and AS3 `Event.RESIZE` on the stage, once per change, before the next frame's scripts.
- [ ] **Step 3: Read the options in `FlintPlayer::new`.**
- [ ] **Step 4: Check against Ruffle with config only.** Add `scale` and `salign` query parameters to `tools/bench/harness/flint.html` (passed to `mount`, which forwards unknown engine options until Task 4 names them) and `ruffle.html` (passed in Ruffle's config), and a `--size WxH` option to `capture.mjs`. Capture `riddleschool` at 900x400 in each of the four modes with `salign=TL` in both players and compare at tolerance 2. Expected: all pass. (`scale.html` in Task 5 later checks the same through the drop-in.)
- [ ] **Step 5: Re-run the 55GMS capture compare** as in Task 1 Step 4. Expected: unchanged.
- [ ] **Step 6: Commit** — `feat(core): stage scale modes and alignment`

### Task 3: ExternalInterface

**Files:**
- Create: `crates/flint-core/src/external.rs`
- Modify: `crates/flint-core/src/lib.rs` (`PlayerConfig.external`), AVM1 builtins (`flash.external.ExternalInterface`), AS3 `flash.external.ExternalInterface` (already declared in `crates/flint-core/src/avm2/decls.txt:272`)
- Modify: `crates/flint-web/src/lib.rs`

**Interfaces:**
- Produces in flint-core:
  ```rust
  pub enum ExtValue { Undefined, Null, Bool(bool), Number(f64), String(String), Array(Vec<ExtValue>), Object(Vec<(String, ExtValue)>) }
  pub trait ExternalHost {
      fn available(&self) -> bool;
      fn object_id(&self) -> Option<String>;
      fn call(&mut self, name: &str, args: &[ExtValue]) -> ExtValue;
  }
  impl Player {
      pub fn exposed_callbacks(&self) -> Vec<String>;
      pub fn call_exposed(&mut self, name: &str, args: &[ExtValue]) -> ExtValue;
  }
  ```
  `ExternalInterface.call` is synchronous, as in Flash. `addCallback(name, …)` registers; `call_exposed` runs the function now (outside the frame loop) under the normal script limits and returns its result converted to `ExtValue` (functions and display objects convert to `Null`).
- Produces `FlintPlayer` option `externalInterface: { available: boolean, objectId: string | null, call: (name: string, args: any[]) => any }` and methods `exposed_callbacks() -> Array<string>`, `call_exposed(name: string, args: Array) -> any`, and event `flint:callbackadded` with `{ name }`.
- JS↔`ExtValue` conversion lives in flint-web: arrays to `Array`, plain objects to `Object`, everything else that is not a primitive to `Null`; cycles stop at depth 64 as `Null`.

- [ ] **Step 1: Write `external.rs`** and the `ExternalHost` plumbing; with no host, `available` is `false` and `call` returns `null`, as Flash does when scripting is off.
- [ ] **Step 2: AVM1** `flash.external.ExternalInterface`: `available`, `objectID`, `call(name, ...args)`, `addCallback(name, instance, method)` (the call's `this` is `instance`).
- [ ] **Step 3: AS3** `ExternalInterface`: `available`, `objectID`, `marshallExceptions` (stored, no effect), `call(name, ...args)`, `addCallback(name, closure)`.
- [ ] **Step 4: flint-web**: the option, the two methods, the event.
- [ ] **Step 5: Fixture SWFs.** Add `flint-census fixture <name> --out <file>` (Create: `tools/flint-census/src/fixture.rs`), a minimal AVM1 SWF writer (header, `SetBackgroundColor`, one `DoAction`, `ShowFrame`, `End`) with a tiny action assembler (push of strings/numbers/null, `GetVariable`, `SetVariable`, `GetMember`, `CallMethod`, `CallFunction`, `DefineFunction2`, `GetURL2`, `Trace`, `Pop`). Fixtures, committed under `tools/bench/compat/swf/`:
  - `trace.swf`: `trace("hello")`
  - `fscommand.swf`: `fscommand("hello", "world")`
  - `extif.swf`: `ExternalInterface.addCallback("echo", null, function(x){ return x; }); ExternalInterface.call("fromMovie", 42, "s", [1,2], {k: true});`
- [ ] **Step 6: Commit** — `feat(core): ExternalInterface for AVM1 and AS3`

### Task 4: `mount()` options and handle members

**Files:**
- Modify: `loader/flint.js`, `loader/shell.js`, `loader/shell.css`
- Modify: `docs/embedding.md`

**Interfaces:**
- Consumes: Tasks 1–3's options, methods and events.
- Produces new `mount` options (absent = today's behaviour): `data: ArrayBuffer | Uint8Array` (instead of `swf`; no download, the bytes are sniffed and fed directly), `autoplay: "auto" | "on" | "off"` (`"off"`: a play button over the first frame until clicked; default `"auto"`, today's), `unmuteOverlay: "visible" | "hidden"` (`"hidden"`: no Click-to-play overlay, sound stays blocked until the page is clicked), `letterbox: "on" | "off" | "fullscreen"` (default `"fullscreen"`; Flint today always letterboxes: `"off"` fills the bars with the movie's background instead), `menu: boolean` (default `true`; `false` leaves the browser's own context menu), `preloader: boolean` (default `true`; `false` hides the loading bar), `scale`, `salign`, `forceScale`, `backgroundColor`, `frameRate`, `maxExecutionDuration`, `upgradeToHttps`, `allowNetworking`, `openUrlMode`, `urlRewriteRules`, `externalInterface` (passed through).
- Produces new handle members: `play()`, `pause()`, `get isPlaying`, `get volume` / `set volume(v)`, `get metadata` (the Task 1 object or `null`), `exposedCallbacks()`, `callExposed(name, args)`, `get container` (the shell's root element).
- Produces: a module-level `selfUrl` used wherever `import.meta.url` is used today, so the same code works when bundled as a classic script: `const selfUrl = typeof __FLINT_SELF_URL__ !== "undefined" ? __FLINT_SELF_URL__ : import.meta.url;`. The ESM build leaves `__FLINT_SELF_URL__` undefined.

- [ ] **Step 1: Implement the options and members.** `data` skips `download()` and pushes the bytes into `pending`, so sniffing and feeding are unchanged.
- [ ] **Step 2: Document** each option and member in `docs/embedding.md`'s tables.
- [ ] **Step 3: Check the budget and the games**

Run: `node loader/build.mjs`, then the Task 1 Step 4 capture/compare on mac-studio.
Expected: build passes the 15 KB gate; compare unchanged.

- [ ] **Step 4: Commit** — `feat(loader): mount options and handle members for embedders`

### Task 5: The compat bench

Write this before the compat code so each later task has pages to turn green.

**Files:**
- Create: `tools/bench/compat.mjs`, `tools/bench/compat/*.html`, `tools/bench/compat/swf/` (from Task 3)
- Modify: `tools/bench/serve.mjs` (serve `{{RUFFLE_JS}}` substitution), `tools/bench/README.md`, `docs/testing.md`

**Interfaces:**
- `node tools/bench/compat.mjs [--page <name,...|all>] [--player ruffle|flint|ruffle,flint]` loads each page twice: once with `{{RUFFLE_JS}}` replaced by `/tools/bench/node_modules/@ruffle-rs/ruffle/ruffle.js`, once by `/loader/dist/ruffle.js`. Each page sets `window.__compat = { done: true, result: {...} }` when finished (timeout 20 s). The runner deep-compares the two `result` objects (keys listed in the page's `data-compare` attribute, so timing values can be left out), takes screenshots where a page sets `data-shot`, and writes `bench/out/compat.md`: one row per page, pass when results are equal and screenshots match at tolerance 2.
- Pages (each also asserts its own expectations into `result.ok`):

| Page | Checks |
| --- | --- |
| `embed.html` | bare `<embed src="swf/trace.swf" width=550 height=400>` becomes a `ruffle-embed` of 550x400; `readyState` reaches 2 |
| `object.html` | `<object classid="clsid:D27CDB6E-AE6D-11cf-96B8-444553540000">` with `movie` and `flashvars` (`a=1`) params becomes `ruffle-object`; `ruffle().loadedConfig.parameters.a === "1"` |
| `create.html` | `newest().createPlayer()` + `load({ url, parameters })`: promise resolves; `metadata.width/height/swfVersion`; `isPlaying`; `pause()`; `volume = 0.5` reads 0.5 |
| `data.html` | `load({ data: <ArrayBuffer of trace.swf> })` plays |
| `config-late.html` | Review Focus 1 |
| `polyfills-off.html` | `config.polyfills = false` leaves the `<embed>` alone |
| `dynamic.html` | an `<embed>` added by script after load is replaced |
| `two-players.html` | Review Focus 2 (counts wasm fetches with `performance.getEntriesByType("resource")`) |
| `remove.html` | Review Focus 4 (`readyState`, no rAF callbacks after removal via a patched `requestAnimationFrame` counter) |
| `reload.html` | Review Focus 5 |
| `trace.html` | `traceObserver` receives `hello` |
| `fscommand.html` | `onFSCommand` and `ruffle().addFSCommandHandler` receive `("hello", "world")` |
| `extif.html` | page `fromMovie` receives `[42, "s", [1,2], {k:true}]`; `player.echo("x") === "x"` |
| `scale.html` | Task 2 |
| `css.html` | page CSS `ruffle-embed { width: 100%; min-height: 98vh }` sizes the player |
| `site-murder.html`, `site-flash.html`, `site-config.html` | copies of three 55GMS pages (`static/misc/murder/index.html`, `static/misc/flash/index.html`, one page with `RufflePlayer.config`) with `<base>` pointing at `/corpus/` and the script tag at `{{RUFFLE_JS}}`; plus `site-base.html` for Review Focus 3, with `<base>` on a second local port `serve.mjs` also listens on |

- [ ] **Step 1: Write the runner and pages.**
- [ ] **Step 2: Run with Ruffle only**

Run: `node tools/bench/compat.mjs --player ruffle`
Expected: every page's `result.ok` is true (this proves the pages test real Ruffle behaviour). Where Ruffle disagrees with a page's expectation, fix the page, not the expectation of Flint.

- [ ] **Step 3: Run with both**

Run: `node tools/bench/compat.mjs`
Expected: FAIL on every page (no `loader/dist/ruffle.js` yet).

- [ ] **Step 4: Commit** — `test(bench): compat pages comparing Flint's ruffle.js with Ruffle's`

### Task 6: Config and the `RufflePlayer` global

**Files:**
- Create: `loader/compat/config.js`, `loader/compat/api.js`, `loader/ruffle-compat.js`
- Modify: `loader/build.mjs` (second output `dist/ruffle.js`: IIFE, `define: { __FLINT_SELF_URL__: "document.currentScript.src" }` captured at script start, budget 25 KB brotli)

**Interfaces:**
- `config.js`:
  - `export const DEFAULTS` — Ruffle 0.8's defaults for every key it accepts (read them from the reference build; at least `autoplay: "auto"`, `unmuteOverlay: "visible"`, `letterbox: "fullscreen"`, `backgroundColor: null`, `scale: "showAll"`, `salign: ""`, `forceScale: false`, `quality: "high"`, `menu: true`, `contextMenu: "on"`, `allowScriptAccess: false`, `maxExecutionDuration: 15`, `upgradeToHttps: true`, `openUrlMode: "allow"`, `allowNetworking: "all"`, `logLevel: "error"`, `polyfills: true`, `publicPath: null`, `splashScreen: true`, `preloader: true`, `parameters: null`, `socketProxy: []`, `fontSources: []`, `defaultFonts: {}`, `urlRewriteRules: []`, `frameRate: null`, `base: null`, `wmode: "window"`, `allowFullscreen: false`).
  - `export function mergeConfig(...layers: object[]): object` — later layers win, `undefined` values skipped.
  - `export function toMountOptions(config: object, source: { url?: string, data?: ArrayBuffer, parameters?: object|string }, ctx: { selfUrl: string, element: HTMLElement }): object` — maps onto Task 4's options: `publicPath` → `engineBase` and `fontBase`; `base` → `base`; `parameters` (config's, then source's) → `params`; `quality` string; `menu === false || contextMenu === "off"` → `menu: false`; `splashScreen === false || preloader === false` → `preloader: false`; `allowScriptAccess` true or `"always"`, or `"sameDomain"` with a same-origin SWF → `externalInterface.available`; `objectId` from the element's `id` or `name`. Unknown keys are ignored; `logLevel` gates console traces.
- `api.js`: `export function installGlobal(selfUrl: string): void` — keeps whatever object the page already has at `window.RufflePlayer` (its `config` included) and adds `newest()`, `createPlayer()` (via `newest()`), `sources`, `invoked`, `version: "0.8.0"` (the API level copied), `superseded()`; if the page later assigns a new `RufflePlayer` object, an accessor on `window` re-installs the methods onto it and keeps its `config`.

- [ ] **Step 1: Write `config.js` and `api.js`, and the entry `ruffle-compat.js` that calls `installGlobal` and (Task 8) the polyfill.**
- [ ] **Step 2: Build**

Run: `node loader/build.mjs`
Expected: both outputs within budget.

- [ ] **Step 3: Commit** — `feat(loader): Ruffle config mapping and RufflePlayer global`

### Task 7: The player elements

**Files:**
- Create: `loader/compat/element.js`

**Interfaces:**
- Consumes: `mount()` (Task 4), `mergeConfig`/`toMountOptions` (Task 6).
- Produces: `export class FlintRufflePlayer extends HTMLElement`, registered as `ruffle-player`; `RuffleObject` and `RuffleEmbed` subclasses registered as `ruffle-object` and `ruffle-embed` (skip any name already defined). A shadow root holds one `div` that `mount()` fills; the element is `display: inline-block` by default with Flash's default size 550x400 unless width/height attributes or CSS say otherwise.
- Members, matching Ruffle 0.8: `config` (per-player config, merged over the global one), `loadedConfig` (the merged config of the current movie, `null` before `load`), `load(options: string | { url, parameters, ...config } | { data, ...config }): Promise<void>`, `play()`, `pause()`, `isPlaying`, `volume`, `readyState` (0 nothing, 1 loading, 2 loaded), `metadata`, `fullscreenEnabled`, `isFullscreen`, `enterFullscreen()`, `exitFullscreen()`, `requestFullscreen()`, `suspend()`, `resume()`, `suspended`, `traceObserver` (property), `onFSCommand` (property, `(command, args) => boolean`), `downloadSwf()` (downloads the loaded bytes via an `<a download>`), `displayMessage(message: string)` (shows it in Flint's error overlay), `ruffle(version = 1)` returning an object with the same members plus `addFSCommandHandler(fn)`. Events dispatched on the element: `loadedmetadata` (on `flint:metadata`), `loadeddata` (on `flint:loaded`).
- After `load`, each name in `exposedCallbacks()` (and on every later `flint:callbackadded`) becomes a method on the element calling `callExposed`. `disconnectedCallback` destroys the player; `load()` destroys the previous one first and rejects its pending promise.

- [ ] **Step 1: Implement.**
- [ ] **Step 2: Run the compat bench**

Run: `node loader/build.mjs && node tools/bench/compat.mjs --page create,data,config-late,two-players,remove,reload,trace,fscommand,extif,scale,site-flash,site-config`
Expected: all listed pages pass.

- [ ] **Step 3: Commit** — `feat(loader): ruffle-player, ruffle-object and ruffle-embed elements`

### Task 8: The `<object>`/`<embed>` polyfill

**Files:**
- Create: `loader/compat/polyfill.js`
- Modify: `loader/ruffle-compat.js`

**Interfaces:**
- Produces `export function startPolyfill(): void` — when `config.polyfills !== false` (read at the time each element is seen), replaces, on `DOMContentLoaded` (or at once if the DOM is ready) and for every later insertion through a `MutationObserver` on `document`:
  - `<object>` whose `type` is `application/x-shockwave-flash`, whose `classid` is `clsid:D27CDB6E-AE6D-11cf-96B8-444553540000` (any case), or whose `data`/`movie` param ends in `.swf` (query and fragment ignored) → `ruffle-object`;
  - `<embed>` with that `type` or a `src` ending in `.swf`, not inside an object already replaced → `ruffle-embed`.
- The replacement copies `id`, `name`, `class`, `style`, `width`, `height`, `align`; reads `flashvars`, `allowScriptAccess`, `wmode`, `bgcolor`, `base`, `quality`, `scale`, `salign`, `menu`, `play`, `loop` from attributes and `<param>`s into the element's config; and calls `load({ url, parameters })` with the URL resolved against `document.baseURI`. `<embed>`s inside an `<object>` that is itself a Flash object are skipped. Elements Ruffle skips (`data-ruffle-polyfilled`, a `noembed` fallback chosen by the page) are skipped the same way.

- [ ] **Step 1: Implement.**
- [ ] **Step 2: Run the whole compat bench**

Run: `node loader/build.mjs && node tools/bench/compat.mjs`
Expected: every page passes, and `bench/out/compat.md` shows equal results for Ruffle and Flint.

- [ ] **Step 3: Commit** — `feat(loader): replace Flash object and embed elements like Ruffle`

### Task 9: Release and documentation

**Files:**
- Modify: `tools/release.sh` (stage `loader/dist/ruffle.js` as `ruffle.js`), `tools/size.mjs` (gate for `ruffle.js`, 25 KB brotli)
- Modify: `docs/embedding.md` (new section "Using Flint in place of Ruffle"), `README.md` (one paragraph under Embedding), `loader/README.md`

- [ ] **Step 1: Stage and document.** The doc explains: replace the folder that held Ruffle's `ruffle.js` with a Flint release folder (or point the script tag at Flint's `ruffle.js`); which config keys take effect and which are accepted and ignored; that the player shows Flint's own shell; saves carry over because the keys already match.
- [ ] **Step 2: Full check**

Run (on mac-studio): `ASSETS_DIR=<tmp>/assets ./tools/release.sh 1.0.0` then `node tools/bench/compat.mjs` and the 55GMS capture compare from Task 1.
Expected: size gates pass, compat all green, 55GMS compare unchanged.

- [ ] **Step 3: Commit** — `docs: using Flint as a drop-in for Ruffle`
