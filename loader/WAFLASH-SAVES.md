# WAFlash Save Storage Format

Documented from `55gms/assets@28f2cc395f1ef1e4b81711e0e99ceab58ce29bb1`:
`misc/flash/waflash/waflash-player.min.js`, `waflash.min.js`, and `waflash.wasm`.

## Storage locations

WAFlash uses two browser storage mechanisms for Flash `SharedObject` data:

1. **Emscripten IDBFS (`indexedDB` database `"/waflashso"`)**
   - Mounted at virtual path `"/waflashso"` on startup (`Le.mkdir("/waflashso"); Le.mount(IDBFS, {}, "/waflashso"); Le.syncfs(true, ...)`).
   - IndexedDB database name: `"/waflashso"`, schema version `21`, object store `"FILE_DATA"`.
   - Keys are Emscripten virtual file paths under `"/waflashso/..."` (for example `"/waflashso/<domain>/<path>/<name>.sol"` or `"/waflashso/<name>.sol"`).
   - Values are IDBFS file records `{ timestamp: Date, mode: number, contents: Uint8Array }`.
   - `contents` is a standard Flash Local Shared Object (`.sol`) binary file (TCSO format).

2. **`localStorage` byte-array entries (`Bf` / `qf` JS imports in `waflash.min.js`)**
   - `qf(keyPtr, bufPtr, len)` writes `localStorage.setItem(key, JSON.stringify(Array.from(uint8Array)))` — a JSON array of unsigned bytes (`[0, 191, ...]`).
   - `Bf(keyPtr)` reads `localStorage.getItem(key)` and parses `new Uint8Array(JSON.parse(str))`.
   - The decoded byte array is a standard Flash `.sol` binary file (TCSO format).

## Binary `.sol` (TCSO) encoding

Both storage locations store raw Flash `.sol` bytes:

- Bytes `0..2`: header magic `0x00 0xBF`
- Bytes `2..6`: big-endian `u32` body length (`totalLength - 6`)
- Bytes `6..16`: signature `"TCSO\x00\x04\x00\x00\x00\x00"`
- Next: big-endian `u16` length + UTF-8 SharedObject `name`
- Next: big-endian `u32` AMF encoding version (`0` = AMF0, `3` = AMF3)
- Remainder: sequence of `(propertyName, amfValue, 0x00)` records.

## Mapping to Flint (Ruffle-compatible) SharedObjects

- **Target key**: `FlintPlayer.shared_object_key(movieUrl, name, localPath)` ->
  `<host>/<localPath>/<name>` (or `<host>/<swfPath>/<name>` when no local path
  is specified, and `<host>//<name>` when `localPath` is `"/"`).
  - A WAFlash path `"/waflashso/<host>/<dir>/<name>.sol"` (or a `localStorage`
    key of the same shape) is imported only when `<host>` is this page's host
    and `<dir>` is the SWF's own path (no local path) or one of its parent
    folders (that folder as the local path). jsDelivr's `@<commit>` may differ.
    Anything else, a bare `<name>` included, is skipped: several games share
    the file name `swf.swf`, so it could be another game's save.
  - The SharedObject `name` comes from the TCSO header.
- **Target value**: Standard base64 encoding of the raw `.sol` bytes (identical to
  Ruffle's web storage and Flint's `flint-avm1`/`flint-core` SharedObject loader).
  Only raw TCSO bytes are imported.

## Non-destructive & conflict rules

- Original WAFlash `localStorage` entries and `"/waflashso"` IndexedDB records
  are **never** modified or deleted.
- Import runs once per game, gated by `localStorage` key
  `flint:imported:<gameId>` = ISO-8601 timestamp. The key is written only when
  the `"/waflashso"` database was read in full (or does not exist), so a failed
  read is tried again on the next start.
- If a Flint/Ruffle key already exists for the same target key, the two saves
  are never merged: a game progress reader (mirroring `55GMS/utils/saveProgress.js`
  rules for Papa's games, Plants vs. Zombies, and Learn to Fly 3) compares
  progress metrics. The WAFlash save replaces it only when it is ahead; when
  tied or undecidable the existing save is kept.
