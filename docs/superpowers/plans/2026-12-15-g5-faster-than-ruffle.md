# G5: Faster than Ruffle Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Show, per SWF, that Flint starts sooner, runs smoother and uses less memory than Ruffle across a sample of the wide corpus, and fix it where it does not.

**Architecture:** The existing `perf.mjs` runs over a fixed, stratified sample of the wide corpus with Ruffle as the reference. A report marks each SWF pass or fail on three measures. Failures are profiled and fixed, worst first, until every SWF in the sample passes. The 55GMS launch gate runs alongside, unchanged.

**Tech Stack:** Playwright (`tools/bench/perf.mjs`), Chrome tracing, `wasm-pack --profiling` builds.

**Spec:** `docs/superpowers/specs/2026-12-15-general-player-ruffle-compat-design.md` (section "3. Faster than Ruffle").

## Global Constraints

- Gate, per SWF that both players run: Flint's first-frame time, 1%-low FPS and peak memory are each no worse than Ruffle's, on both the `normal` and `chromebook` profiles, median of 3 runs.
- The 55GMS gate is unchanged: 1%-low FPS no worse than the old player's, 25% rule for first-frame time.
- The bench on the Mac is sensitive to other load: rerun a surprising number alone before acting on it.
- Speed work may not change what a SWF draws: the capture compare of the sample against Ruffle must not get worse.
- Runs on `ssh mac-studio` with modest parallelism (`--jobs 2`). Semantic commits, no Claude co-author trailer.

## Review Focus

1. A SWF whose frame rate is capped by its own header (e.g. 12 fps): FPS is measured as the share of its own rate kept up with (as `perf.mjs` does), so a slow-by-design movie is not a pass or a fail by accident. Pinned in Task 1.
2. Ruffle's startup includes its larger wasm; Flint on the extended engine with a restart (G2 Task 5) pays two engine loads: first-frame time is measured from page start, restarts included. Pinned in Task 1.
3. A SWF that runs out of memory or crashes in one player only: recorded as a fail for that player with the reason, not dropped from the sample. Pinned in Task 1.
4. Thermal and background noise on the Mac: a SWF that fails by under 5% is rerun alone before it counts. Pinned in Task 2.
5. The drop-in path (`ruffle.js` + `<embed>`) has its own costs (polyfill scan, custom elements): the startup measure covers it too. Pinned in Task 1.

---

### Task 1: The wide perf sample and report

**Files:**
- Create: `tools/bench/sample.mjs`, `bench/wide-sample.json` (committed list of ids)
- Modify: `tools/bench/perf.mjs` (`--manifest`, `--sample <file>`, `--harness flint|flint-compat`), `tools/bench/report.mjs` (`--wide`), `tools/bench/harness/` (new `flint-compat.html`: the SWF in a bare `<embed>` with `loader/dist/ruffle.js`)

**Interfaces:**
- `node tools/bench/sample.mjs --size 200` picks from `census-wide/SMOKE.md`'s *both run* set: half AVM1, half AS3; within each, spread over SWF size quartiles and over the feature groups (video, filters-heavy, Stage3D, plain); fixed seed, written to `bench/wide-sample.json`.
- `node tools/bench/perf.mjs --manifest corpus-wide/manifest.json --sample bench/wide-sample.json --player flint,ref --profile normal,chromebook --runs 3 --harness flint-compat --out bench/perf-wide` measures from navigation start (Review Focus 2, 5), records failures with reasons (Review Focus 3).
- `node tools/bench/report.mjs --wide bench/perf-wide` writes `bench/out/perf-wide.md`: per SWF and profile, the three measures for both players and pass/fail, sorted worst first by Flint/Ruffle ratio; a summary of passes.

- [ ] **Step 1: Implement and run once.** Commit `bench/wide-sample.json`, the tools and a copy of the first report as `bench/PERF-WIDE.md` — `feat(bench): Flint against Ruffle on a wide-corpus sample`.

### Task 2: Fix the losers

- [ ] **Step 1..n: For the worst failing SWF:** rerun it alone (Review Focus 4); if it still fails, profile with a `--profiling` build and Chrome tracing (`perf.mjs --trace`), find the cause, fix it, rerun that SWF plus the 55GMS gate. One commit per cause (`perf(<crate>): …`), not per SWF; a fix often clears several. Repeat until `perf-wide.md` shows no fails, or a remaining fail is written up in `bench/PERF-WIDE.md` with its cause and why it cannot be fixed in Flint (for example a measure dominated by the browser).

### Task 3: Final run

- [ ] **Step 1: Full run of the sample, the 55GMS gate (`report.mjs`) and the compat bench.**
Expected: every sample SWF passes on both profiles; 55GMS gate passes as before; compat green.
- [ ] **Step 2: Replace `bench/PERF-WIDE.md` with the final report and add a line to `README.md`'s Status** with the result. Commit — `docs: Flint against Ruffle on the wide corpus`.
