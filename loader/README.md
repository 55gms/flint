# Loader

`flint.js` is the script pages load. It exports `mount(container, options)`.

- `flint.js`: reads the start of the SWF to choose between the AVM1-only engine and the full one, compiles that engine while the movie downloads, hands the player the bytes already read, and resumes a failed download where it stopped.
- `shell.js`, `shell.css`: the UI around the canvas: loading screen (the Flint mark fills as the movie downloads, with MB and speed under it), click-to-play audio, right-click menu, error screens, key guard.
- `waflash-import.js`: imports a game's existing WAFlash saves once; the format is in [`WAFLASH-SAVES.md`](WAFLASH-SAVES.md).

`node build.mjs` (after `npm ci`) bundles and minifies them, with the CSS inlined, into `dist/flint.js`, and fails if that is over 15 KB brotli. The unbundled `flint.js` also runs as it is, loading `shell.css` next to it.

How to use it: [docs/embedding.md](../docs/embedding.md).
