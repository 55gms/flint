# G4: Coverage wave 2, the runtime Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Close the rest of the wide corpus's gaps: missing AS3 and AVM1 members, missing tags and drawing features, the Flash Text Engine and TLF, Stage3D, and camera and microphone, until the "only Ruffle runs" list in `census-wide/SMOKE.md` is empty or every entry left is a Ruffle-only quirk written down as such.

**Architecture:** Most of this is many small additions driven by `census-wide/GAPS.md`, done in batches, each batch checked on the SWFs that need it. Three large subsystems get their own tasks: the text engine (`flash.text.engine`, used by TLF), Stage3D (`flash.display3D`, AGAL translated to GLSL ES 3.0 on WebGL2) and media capture. Large subsystems go behind the `extended` feature.

**Tech Stack:** Rust (flint-core, flint-avm1, flint-avm2, flint-render), WebGL2, `getUserMedia`.

**Spec:** `docs/superpowers/specs/2026-12-15-general-player-ruffle-compat-design.md` (section "2. General coverage").

## Global Constraints

- A gap counts as closed when `flint-census gaps` no longer lists it and the SWFs that needed it run in `smoke.mjs`, with a capture compare against Ruffle at tolerance 2 (5 for Stage3D, whose rasterisation may differ) where they draw.
- Where Ruffle itself does something wrong, Flash's documented behaviour wins; note the SWF and the difference in `bench/RENDER-ISSUES.md` (or a new `bench/BEHAVIOUR-ISSUES.md` for script behaviour).
- Lean engines keep their size gates; the text engine, Stage3D and capture live behind `extended`.
- No unit tests; census and bench only. Heavy runs on `ssh mac-studio`. Semantic commits, no Claude co-author trailer.

## Review Focus

1. A member that exists in Flint but behaves differently from Flash on an edge value (negative index, `NaN`, `null` argument) — the most common way "covered" SWFs still break. Each batch in Task 1 checks its members' edge arguments against Ruffle with a fixture SWF (AS3 fixtures need a compiler: Task 1 Step 1).
2. A Stage3D context lost mid-game (`webglcontextlost`): the movie receives `Event.CONTEXT3D_CREATE` again after restore and its resources are recreated by its own handler, as Flash does. Pinned in Task 4.
3. A camera or microphone the user refuses: `Camera.getCamera()` still returns an object whose `muted` is true and a `StatusEvent` with `Camera.Muted` fires, with no exception. Pinned in Task 5.
4. TLF text with right-to-left and mixed scripts: lines break and order the same as Ruffle's or, where Ruffle lacks it, as the browser's own bidi on the same string. Pinned in Task 3.
5. An AS3 SWF that loads a child SWF built for an older AVM (AVM1 inside AS3, `AVM1Movie`): it plays and does not take over the parent's timeline. Pinned in Task 2.

---

### Task 1: Member and built-in gaps, in batches

**Files:**
- Create: `tools/as3-fixtures/` (sources `*.as` and a build script), `tools/bench/compat/swf/as3/*.swf` (built fixtures, committed)
- Modify: flint-avm2 `builtins/`, flint-core `avm2/`, flint-avm1 `builtins/`, `crates/flint-avm2/COVERAGE.md` (regenerate)

**Interfaces:**
- AS3 fixtures are compiled with the Apache Flex SDK's `mxmlc` (or `asc2` from the AIR SDK) run in a container on mac-studio by `tools/as3-fixtures/build.sh`; the compiler is not a project dependency, only the built `.swf`s are committed. AVM1 fixtures use `flint-census fixture` from G1 Task 3.
- A fixture traces one line per checked expression (`trace(expr)`), and `node tools/bench/compat.mjs --traces <fixture>` compares Flint's traces with Ruffle's line by line (add `--traces` to the runner here).

- [ ] **Step 1: Set up the AS3 fixture build** and one fixture, `as3/smoke.as`, that traces 10 known values; check it runs the same in both players. Commit — `test(bench): AS3 fixture build and trace comparison`.
- [ ] **Step 2..n: One batch per commit.** Take the next 25 rows of `GAPS.md`'s AVM2 class/member and AVM1 built-in tables (by "only missing feature" count, then total). For each, implement it, add its edge-argument checks to a fixture for that class, compare traces with Ruffle, re-run `smoke.mjs --game <ids that needed the batch>`. Commit each batch as `feat(avm2): <classes in the batch>` or `feat(avm1): …`. Stop when the tables have no row with a SWF count above zero, then regenerate `crates/flint-avm2/COVERAGE.md` from the wide census.

### Task 2: Tags, drawing and display gaps

**Files:**
- Modify: flint-swf, flint-core, flint-render as `GAPS.md`'s tag, fill, filter, blend-mode and bitmap-kind tables require. Expected from Flash's tag set and not yet in Flint: `DefineFont4`/`DefineText` CFF fonts (also needed by Task 3), `DefineBinaryData` edge cases, `ImportAssets`/`ImportAssets2` (shared libraries loaded from another SWF), `DefineScalingGrid` on buttons, `CSMTextSettings` (advanced anti-aliasing), `PlaceObject3` cache-as-bitmap and visible flags, `DefineFontAlignZones`, `AVM1Movie` inside AS3 (Review Focus 5).

- [ ] **Step 1: One commit per tag or drawing feature**, each with a capture compare on the SWFs that use it. `ImportAssets` loads the exporting SWF relative to the importer's URL and waits for it before the importing frame completes, as Flash does.

### Task 3: The Flash Text Engine and TLF

**Files:**
- Create: `crates/flint-core/src/fte/` (`mod.rs`, `block.rs`, `line.rs`, `shaping.rs`), AS3 classes `flash.text.engine.*` (`TextBlock`, `TextLine`, `ElementFormat`, `FontDescription`, `TextElement`, `GraphicElement`, `GroupElement`, `TextLineMetrics`, `TabStop`, `SpaceJustifier`, `EastAsianJustifier`, `TextBaseline`, `BreakOpportunity`, …)

**Interfaces:**
- `TextBlock.createTextLine(previousLine, width)` breaks with UAX #14 line breaking and orders with UAX #9 bidi (the `unicode-linebreak` and `unicode-bidi` crates, MIT/Apache), shaping glyphs from embedded `DefineFont4` (CFF) fonts or device fonts. TLF itself is ActionScript inside the SWF (the `textLayout` library), so only the engine classes are native.

- [ ] **Step 1: Implement and check TLF-using SWFs from `GAPS.md`**, including an RTL one (Review Focus 4). Commit — `feat(text): Flash Text Engine`

### Task 4: Stage3D

**Files:**
- Create: `crates/flint-render/src/stage3d/` (`context.rs`, `agal.rs`, `program.rs`), AS3 `flash.display3D.*` (`Context3D`, `Program3D`, `VertexBuffer3D`, `IndexBuffer3D`, `Texture`, `CubeTexture`, `RectangleTexture`, `VideoTexture` only if `GAPS.md` lists it) and `flash.display.Stage3D`

**Interfaces:**
- `agal.rs`: `pub fn translate(vertex: &[u8], fragment: &[u8]) -> Result<(String, String), String>` producing GLSL ES 3.00 for AGAL versions 1 and 2; samplers and their flags become uniforms set at draw time.
- Each `Stage3D` draws into its own framebuffer, composited under the display list in `stage3Ds` order. `Context3D.present()` marks the framebuffer ready for the next composite. `requestContext3D` with `Context3DProfile` `baseline`, `baselineExtended`, `standard*`; `driverInfo` reports `"OpenGL (Flint WebGL2)"`.
- Context loss: re-dispatch `Event.CONTEXT3D_CREATE` after restore (Review Focus 2).

- [ ] **Step 1: AGAL translator**, checked on the AGAL blobs found in `census-wide` SWFs (`flint-census` dumps them). Commit — `feat(stage3d): AGAL to GLSL translation`
- [ ] **Step 2: Context3D and resources**, capture compare on Stage3D SWFs (Starling and Away3D games are the likely ones). Commit — `feat(stage3d): Context3D on WebGL2`

### Task 5: Camera and microphone

**Files:**
- Modify: AVM1 `Camera`, `Microphone`, `Video.attachVideo(camera)`; AS3 `flash.media.Camera`, `Microphone`, `Video.attachCamera`; flint-web `capture.rs`

**Interfaces:**
- `getCamera()`/`getMicrophone()` ask the browser only when the movie attaches the device (to a `Video`, or by setting `Microphone` `activityLevel` listeners / `SampleDataEvent`). Refused or absent: `muted = true`, `StatusEvent` `Camera.Muted`/`Microphone.Muted` (Review Focus 3). Frames come from a hidden `<video>` drawn into the bitmap each frame; microphone samples through an `AudioWorklet`.

- [ ] **Step 1: Implement**, check with a fixture on a machine with a fake device (`--use-fake-device-for-media-stream` in Playwright). Commit — `feat(media): camera and microphone`

### Task 6: Wave check

- [ ] **Step 1: Re-run** smoke, gaps, compat and the 55GMS capture compare as in G3 Task 8.
Expected: "only Ruffle runs" in `SMOKE.md` is empty, or each remaining row has a note in `SMOKE.md` saying why (Ruffle-only quirk, broken SWF, needs a dead server).
- [ ] **Step 2: Update `README.md`'s Status section and `census/COVERAGE.md`'s note** to say Flint is a general player, with the wide-corpus numbers. Commit — `docs: Flint's coverage across the wide corpus`
