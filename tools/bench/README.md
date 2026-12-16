# Flint bench

Playwright scripts that run Flint and the reference players (Ruffle, WAFlash) on the corpus games, compare what they draw and measure how fast they run. The full guide is [docs/testing.md](../../docs/testing.md).

| Script | What it does |
| --- | --- |
| `serve.mjs` | Static server over the repository, for the dev viewer and the harness pages |
| `capture.mjs` | Screenshots at fixed times, or library contact sheets |
| `record.mjs` | Records a person playing a game into `scripts/<id>.json` |
| `play.mjs` | Replays a recorded script and captures each checkpoint |
| `compare.mjs` | Pixel comparison of captures, sheets or checkpoints |
| `perf.mjs` | First-frame time, frame rate, memory and bytes, on normal and Chromebook profiles |
| `report.mjs` | The launch report, from all of the above |

Support files: `harness/` (one page per player), `clock.js` (the driven clock replays share), `probe.js` (in-page measurements), `fit.mjs` (the bench's stage size), `scripts/` (recorded playthroughs), `pvz-assets.json` (the files Plants vs. Zombies downloads).

```sh
npm ci
npx playwright install chromium
```
