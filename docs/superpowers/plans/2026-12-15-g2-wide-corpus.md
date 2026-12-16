# G2: Wide corpus, gap ranking and the extended engine Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Measure how far Flint is from "any SWF from any site" on a few thousand real SWFs, rank what is missing, make a movie that needs something missing say so clearly, and give heavy new features an engine of their own so the 55GMS games don't pay for them.

**Architecture:** A fetch script builds `corpus-wide/` (same manifest schema as `corpus/`) from the Internet Archive's Flash collections. `flint-census` gains a `gaps` command that ranks missing features by how many SWFs need them. A smoke bench loads every wide-corpus SWF in Flint and in Ruffle and records who runs it. A third engine build, `flint-ext`, carries features behind a new `extended` cargo feature; the lean engines detect when a movie needs them and the loader restarts the movie on `flint-ext` from bytes it kept.

**Tech Stack:** Node 22 scripts, Rust (`flint-census`, `flint-core`, `flint-web`), Playwright.

**Spec:** `docs/superpowers/specs/2026-12-15-general-player-ruffle-compat-design.md` (sections "2. General coverage" and "Constraints").

## Global Constraints

- Flint only: a SWF that needs a missing feature shows Flint's error screen; nothing falls back to Ruffle.
- No regression on the 62 55GMS games; the AVM1-only and full engines stay at their current size gates (`tools/size.mjs`).
- The wide corpus stays out of git (like `corpus/*.swf`); only reports are committed.
- Requests to the Internet Archive use a generic client name (`flint-corpus-fetch`), no personal details, at most 4 at a time.
- No unit tests; bench and census only. Heavy runs on `ssh mac-studio` in a temporary folder.
- Semantic commits, no Claude co-author trailer.

## Review Focus

1. An Internet Archive item with several SWFs (a game plus its loaded parts): the main SWF is chosen and the others are kept beside it under the same relative paths, so its own loads work. Pinned in Task 1.
2. A SWF that the parser rejects or panics on: the census records it as `parse-error` with the message and carries on; one bad file never stops a run. Pinned in Task 2.
3. A SWF that hangs the page (infinite script loop, endless load): the smoke bench times it out at 20 s, records `timeout` and moves on. Pinned in Task 3.
4. A movie on the lean engine that needs an extended feature only in its second frame's ABC: it still restarts on `flint-ext`, and the restart reuses the kept bytes without downloading again. Pinned in Task 5.
5. The same SWF id appearing in two collections: fetched once. Pinned in Task 1.

---

### Task 1: Fetch the wide corpus

**Files:**
- Create: `tools/fetch-wide.mjs`
- Modify: `.gitignore` (`corpus-wide/`), `docs/development.md` (section "The wide corpus")

**Interfaces:**
- `node tools/fetch-wide.mjs [--limit 3000] [--out corpus-wide] [--resume]` lists the items of the archive.org collections `softwarelibrary_flash` and `softwarelibrary_flash_games` through `https://archive.org/advancedsearch.php` (fields `identifier`, sorted by `downloads desc`, so the most played come first), reads each item's file list from `https://archive.org/metadata/<id>`, and downloads its SWFs into `corpus-wide/<id>/`.
- Main SWF: the item's only `.swf`; else the one whose name matches the item's `emulator_start` or `emulator_ext` metadata; else the largest. The others are kept beside it at their paths in the item.
- Writes `corpus-wide/manifest.json`, the schema of `corpus/manifest.json` with `player: "ruffle"` and `file: "corpus-wide/<id>/<main>.swf"`, plus `collection`, `title`, `extra: [paths]`. `status` is `ok`, `no-swf`, `too-large` (over 64 MB) or `error`. Identifiers already in the manifest are skipped.

- [ ] **Step 1: Write the script.**
- [ ] **Step 2: Fetch 50 and look at them**

Run: `node tools/fetch-wide.mjs --limit 50`
Expected: `corpus-wide/manifest.json` has 50 entries, most `ok`; an item with several SWFs has `extra` filled in.

- [ ] **Step 3: Fetch the full corpus** (on mac-studio's disk if this machine's is short; record where in `docs/development.md`)

Run: `node tools/fetch-wide.mjs --limit 3000 --resume`

- [ ] **Step 4: Commit** — `chore(corpus): fetch a wide corpus from the Internet Archive's Flash collections`

### Task 2: Rank the gaps

**Files:**
- Create: `tools/flint-census/src/gaps.rs`
- Modify: `tools/flint-census/src/main.rs` (subcommand), `tools/flint-census/README.md`
- Create (output, committed): `census-wide/GAPS.md`; `.gitignore` `census-wide/*.json`

**Interfaces:**
- `flint-census run --corpus corpus-wide --out census-wide` (existing command) writes `census-wide/census.json`; it must record a per-SWF `parse-error` instead of stopping (Review Focus 2).
- `flint-census gaps --census census-wide/census.json --out census-wide/GAPS.md` compares each SWF's features with `flint_core::features()` and `flint_render::SUPPORTED_FILLS` exactly as `coverage.rs` does, and writes:
  - a summary: SWFs scanned, AVM1/AS3 split, SWFs with **no** missing feature (count and percent), parse errors;
  - one table per kind (tags, AVM1 actions, AVM1 built-ins, AVM2 ops, AVM2 classes, AVM2 members, fills, filters, blend modes, bitmap kinds): feature, number of SWFs that need it, number of SWFs for which it is the **only** missing feature, three example ids; sorted by the second count, then the first;
  - a "close" list: SWFs missing only one or two features, with the features.
- Reuse `coverage.rs`'s comparison by moving it into a shared `fn missing(features: &GameFeatures, supported: &Features) -> Vec<Missing>`.

- [ ] **Step 1: Implement and run**

Run: `cargo run --release -p flint-census -- run --corpus corpus-wide --out census-wide && cargo run --release -p flint-census -- gaps --census census-wide/census.json --out census-wide/GAPS.md`
Expected: `GAPS.md` exists, its summary counts add up to the manifest's `ok` entries.

- [ ] **Step 2: Commit** — `feat(census): rank missing features across the wide corpus`

### Task 3: The smoke bench

**Files:**
- Create: `tools/bench/smoke.mjs`
- Modify: `tools/bench/serve.mjs` (serve `corpus-wide/`), `tools/bench/capture.mjs`, `compare.mjs`, `perf.mjs` (`--manifest <path>`, default `corpus/manifest.json`), `docs/testing.md`
- Create (output, committed): `census-wide/SMOKE.md`

**Interfaces:**
- `node tools/bench/smoke.mjs --manifest corpus-wide/manifest.json --player flint|ref|flint,ref [--game <id,...>] [--jobs 3] [--resume] [--seconds 8]` loads each SWF in the harness at 800x600, waits `--seconds` after `ready` (20 s cap on `ready`), clicks the centre once, waits 2 s more, and records per SWF: `ready` (bool), `firstFrameMs`, `error` (`{ kind, message }` from `flint:error`, or Ruffle's panic/error screen text), `uncaught` (page errors), `blank` (final screenshot one colour), `timeout`. Results: `bench/out/smoke/<player>.json`; screenshots `bench/out/smoke/<player>/<id>.png`.
- `node tools/bench/smoke.mjs --report` joins both into `census-wide/SMOKE.md`: counts of *both run*, *only Ruffle runs* (Flint's priority list, with Flint's error and the SWF's missing features from `census.json`), *only Flint runs*, *neither*. "Runs" means ready, no error screen, not blank.

- [ ] **Step 1: Implement and run on mac-studio**

Run: `node tools/bench/smoke.mjs --manifest corpus-wide/manifest.json --player flint,ref --jobs 3 && node tools/bench/smoke.mjs --report`
Expected: every manifest `ok` entry has a row for each player; a SWF that hangs shows `timeout` (Review Focus 3).

- [ ] **Step 2: Commit** — `feat(bench): smoke run of the wide corpus in Flint and Ruffle`

### Task 4: Say clearly when a movie needs something missing

**Files:**
- Modify: `crates/flint-core/src/lib.rs` (`Request::Error` kind `unsupported-feature`), the tag dispatcher in `crates/flint-core/src/library.rs`/`lib.rs`, the AVM2 linker in `crates/flint-avm2/src/domain.rs`, AVM1 `GetVariable`/`new` of an unknown built-in in flint-avm1
- Modify: `loader/shell.js` (error text), `docs/embedding.md` (the new kind)

**Interfaces:**
- When the movie defines a character with a tag Flint does not implement, or instantiates an AS3 class Flint does not have (`flash.*` only; the movie's own classes are not "missing"), the player emits `flint:error` with `kind: "unsupported-feature"` and `message: "<feature name>"` once per feature, and the shell shows: "This movie uses <feature>, which Flint doesn't support yet." with the Report link. The movie keeps running underneath, as with `as3` errors, so a movie that only touches a feature in passing still plays; the screen has a Dismiss button.
- Missing *members* of a class Flint has are not reported this way; they log once per name to the console as `flint: missing <Class>.<member>`.

- [ ] **Step 1: Implement.**
- [ ] **Step 2: Re-run the smoke bench for Flint and the 55GMS captures**

Run: `node tools/bench/smoke.mjs --manifest corpus-wide/manifest.json --player flint --jobs 3 && node tools/bench/smoke.mjs --report`, then the 55GMS capture compare.
Expected: SWFs listed with missing tags/classes in `GAPS.md` now show `unsupported-feature` in `SMOKE.md`; the 55GMS compare is unchanged and none of the 62 games shows the new screen.

- [ ] **Step 3: Commit** — `feat(core): report movies that need a feature Flint lacks`

### Task 5: The extended engine and restart

**Files:**
- Modify: `crates/flint-core/Cargo.toml`, `crates/flint-web/Cargo.toml` (feature `extended = ["avm2", "flint-core/extended"]`)
- Modify: `crates/flint-core/src/lib.rs` (`Request::NeedsExtended { feature: String }`), the same detection points as Task 4
- Modify: `loader/flint.js` (third engine, restart), `tools/release.sh`, `tools/size.mjs`, `tools/bench/harness/flint.html` (engineBase `ext` entry)

**Interfaces:**
- Produces `pub const EXTENDED_TAGS: &[&str]` and `pub const EXTENDED_CLASSES: &[&str]` in flint-core, empty for now; G3 and G4 add to them as they put features behind `extended`. In a build without `extended`, meeting one of these raises `NeedsExtended` instead of `unsupported-feature`; in a build with it they are just supported.
- Engine files: `flint-ext.js` + `flint-ext.wasm`; `engineBase` object form gains an `ext` entry; `resolveEngineUrls("ext", …)` gives `dir + "flint-ext.js"` / `"flint-ext.wasm"`. A release without `flint-ext.wasm` (404) falls back to `full` the way `avm1` does today.
- Loader: keeps every chunk it feeds (`kept: Uint8Array[]`) until `finish_load` has returned and the first `flint:firstframe` arrived with no `NeedsExtended`, then drops them. On `flint:needsextended` (new canvas event from the `Request`), it destroys the player, makes one on the `ext` engine, feeds `kept`, and carries on the download if it is still running. It does this at most once per mount. The `ruffle.js` build uses the same code.
- `tools/size.mjs --ext` gate: report only for now (no limit), so G3/G4 can see the cost.

- [ ] **Step 1: Implement the feature flag, the request and the loader restart.** To test it before any real extended feature exists, add a bench-only hidden flag: `FlintPlayer` option `benchExtendedTags: ["DefineBitsJPEG3"]` treats those tags as extended.
- [ ] **Step 2: Check the restart**

Run: compat-style page `tools/bench/compat/ext-restart.html` (added here) that mounts `corpus/riddleschool.swf` with `benchExtendedTags` naming a tag it uses only after frame 1.
Expected: one `flint:needsextended`, the movie runs on `flint-ext.wasm`, the SWF was fetched once (Review Focus 4).

- [ ] **Step 3: Size and games**

Run: `./tools/release.sh` steps on mac-studio, `node tools/size.mjs && node tools/size.mjs --avm1 && node tools/size.mjs --ext`, then the 55GMS capture compare.
Expected: lean gates unchanged and passing; compare unchanged.

- [ ] **Step 4: Commit** — `feat: extended engine build and restart on movies that need it`

### Task 6: Pick the next waves

**Files:**
- Modify: `docs/superpowers/plans/2026-12-15-g3-coverage-media.md` and `…-g4-coverage-runtime.md` (task order only)

- [ ] **Step 1: Order G3's and G4's tasks by `GAPS.md` and `SMOKE.md`** — the feature unblocking the most "only Ruffle runs" SWFs first. Features with zero SWFs in the corpus move to the end of their plan with a note; nothing is deleted.
- [ ] **Step 2: Commit** — `docs: order the coverage plans by the wide corpus`
