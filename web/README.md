# Dev pages

Served by `node tools/bench/serve.mjs` (http://localhost:8787/web/…). Both use the engine built into `web/pkg`.

- `dev.html`: the dev viewer. Plays a corpus game with play, pause, step, quality and live stats. Options: `?game=`, `?movieUrl=`, `?seed=`, `?bench=1`.
- `sheet.html`: a library contact sheet, every character of a game drawn at three scales. Options: `?game=<id>&page=<n>[&only=<char id>]`.

`pkg/` and `pkg-avm1/` are build output and ignored by git. See [docs/development.md](../docs/development.md#running).
