# Flint

Flint is a from-scratch Flash player written in Rust and compiled to WebAssembly, built for the 55GMS games site to replace Ruffle and WAFlash. It parses SWF files as a stream, then runs AVM1 and AVM2 content in the browser. The design is in docs/superpowers/specs/2026-12-10-flint-flash-player-design.md in the 55GMS repo.

## Corpus and census

`flint-census` runs `flint-swf` over every SWF the 55GMS site hosts and writes the feature checklist later stages build against.

1. Fetch the corpus (Node 22). It also caches the pinned external resources for Plants vs. Zombies in `corpus/net/pvz/` and verifies their SHA-256 hashes. It reads the game pages of a 55GMS checkout, downloads each SWF into `corpus/` (git-ignored) and writes `corpus/manifest.json` (id, player, URL, sha256, status):

   ```sh
   node tools/fetch-corpus.mjs ~/code/55GMS
   ```

2. Run the census. It writes `census/census.json` (every count per game) and `census/CENSUS.md` (one table per category: how many games use each item, and which):

   ```sh
   cargo run --release -p flint-census -- run [--corpus corpus] [--out census]
   ```

   Games with parse errors or tags with bytes left over are listed at the top of `CENSUS.md`, next to the "Known malformed tags" the SWFs themselves carry.

3. Check the parser against the corpus: the same tags from any chunking of the input (1, 13 and 4096-byte pushes), and no panic or hang on 16 truncated copies and a copy with 64 flipped bytes:

   ```sh
   cargo run --release -p flint-census -- check [--corpus corpus]
   ```

   It prints one line per file and `N/N ok`; both commands exit non-zero on failure.
