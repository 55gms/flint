# Embedding Flint

This page is for putting Flint on a web page. To build the files yourself, see [development.md](development.md#releasing).

## The release files

A release is a folder of static files:

```
flint.js            the loader (ES module): pick an engine, stream the SWF, mount the shell
flint-full.js       wasm-bindgen glue for flint.wasm
flint.wasm          the full engine: AVM1 + AVM2
flint-avm1.js       wasm-bindgen glue for flint-avm1.wasm
flint-avm1.wasm     the AVM1-only engine, smaller, for SWFs without ActionScript 3
fonts/              Noto fonts that stand in for device fonts (Arial, Times, Courier, …)
LICENSE, NOTICE
```

Serve the folder as it is. The loader finds the engines and fonts next to itself, so the files must keep their names and layout unless you pass `engineBase` and `fontBase`. Serve `.wasm` as `application/wasm` so it compiles while it downloads; with another type it still works, only later.

The page needs WebGL2. Without it the player shows an error rather than falling back to another renderer.

## Mounting a player

```html
<div id="game" style="width: 800px; height: 600px"></div>
<script type="module">
  import { mount } from "/flint/flint.js";

  const handle = mount(document.getElementById("game"), {
    swf: "/games/my-game.swf",
  });

  handle.ready
    .then(() => console.log("first frame drawn"))
    .catch((err) => console.error("could not start", err));
</script>
```

`mount` fills the container with the player (100% of its width and height) and returns a handle at once. The movie is scaled to fit the container, keeping its aspect ratio (Flash's `showAll`), so size the container to the shape you want. Loading `flint.js` as a plain script also sets `window.Flint = { mount, version }`.

### Options

| Option | Type | Default | What it does |
| --- | --- | --- | --- |
| `swf` | string | required | URL of the SWF, resolved against `base`. |
| `base` | string | `document.baseURI` | Base URL for `swf`. |
| `movieUrl` | string | the SWF's URL | The URL the movie believes it was loaded from: what `_url` and `loaderInfo.url` report, and what SharedObject keys are made from. See [Saves](#saves). |
| `gameId` | string | `""` | An id for the game. It turns on the one-time WAFlash save import, is shown on the error screen, and selects per-game fixes. |
| `params` | object or string | none | FlashVars: `{ level: "3" }` or `"level=3&name=x"`. Exposed on `_root` (AVM1) and `loaderInfo.parameters` (AS3). |
| `links` | object | none | Rewrites links the movie opens: `{ "<url the movie opens>": "<where to go instead>" }`. See [Links](#links). |
| `engineBase` | string or object | the folder `flint.js` is in | Where the engines are. A folder URL, or `{ full: { glue, wasm }, avm1: { glue, wasm } }` with explicit URLs. |
| `fontBase` | string | `./fonts/` next to `flint.js` | Folder the device fonts are fetched from. |
| `bench` | boolean | `?bench=1` | Deterministic bench mode: seeded random numbers, a clock that advances one frame per frame, and no loading bar or error screen. For tests only. |
| `pageClock` | boolean | `?clock=page` | With `bench`, follow the page's clock instead of the fixed one (used when a test drives the page's time). |
| `plain` | boolean | `?plain=1` | Draw without filters and blend modes, to compare with players that do not draw them. For tests only. |

### The handle

| Member | What it does |
| --- | --- |
| `ready` | A promise that resolves when the first frame has been drawn and rejects if the movie cannot start (no WebGL2, network failure, unsupported SWF). |
| `player` | The underlying `FlintPlayer` once it exists, else `null`. |
| `setMuted(bool)` | Mutes or unmutes the movie. |
| `setQuality(q)` | `0`/`"low"` (no anti-aliasing), `1`/`"medium"`, `2`/`"high"` (the default). |
| `fullscreen()` | Toggles fullscreen on the player, where the browser allows it. Returns a promise. |
| `wasmBytes()` | Size of the engine's WebAssembly memory in bytes. |
| `destroy()` | Stops the movie, cancels downloads, releases WebGL and audio, and removes the player from the page. |

### Events

The player dispatches these on its canvas. They bubble, so you can listen on the container.

| Event | `detail` | When |
| --- | --- | --- |
| `flint:firstframe` | `{ ms }` | The first frame is on screen; `ms` is the time from the start of the load. |
| `flint:loaded` | none | The whole SWF has arrived and been parsed. |
| `flint:error` | `{ kind, message }` | Something went wrong. From the loader, `kind` is `webgl2`, `network`, `unsupported-swf` or `error` (the player could not be created); from the movie, `script-timeout`, `script-recursion` or `as3` (an AS3 error nothing caught). The shell puts up its error screen for the loader's kinds and `script-timeout`. The other two leave the movie playing, as in Flash Player, so the shell only logs them to the console. |
| `flint:fscommand` | `{ command, args }` | The movie called `fscommand`. |
| `flint:audioblocked` | none | The movie wants to play sound but the browser is waiting for a click or key press. |
| `flint:audioresumed` | none | Sound is playing again. |

`trace()` output goes to the browser console, prefixed with `trace:`.

## What the shell does

Around the canvas, `mount` adds a small user interface:

- a thin loading bar along the bottom while the SWF downloads;
- a "Click to play" button when a movie starts sound before the page has been clicked, since browsers keep audio off until then;
- a right-click menu with quality, mute, fullscreen and an About box;
- error screens when the movie cannot play, with a short explanation, and a Try again button for network errors, which resumes the download where it stopped (script errors the game did not catch only go to the console);
- a key guard, so arrow keys, Space, Tab and Page Up/Down go to the game instead of scrolling the page.

The error screen also has a Report link to `/?report=flint&game=<gameId>` on the same site, which is how 55GMS collects reports.

## Saves

Flint stores `SharedObject` data in `localStorage` with the same keys and encoding as Ruffle's web player: the key is `<host>/<path>/<name>` and the value is the base64 of the `.sol` file. So:

- Saves made by Ruffle on the same site load in Flint, provided the movie sees the same URL. If a page used to give Ruffle one URL and now serves the SWF from another (a different CDN, a new commit in the path), pass the old URL as `movieUrl`, so the keys stay the same.
- Saves made by WAFlash are imported once per game when you pass `gameId`. The originals are never changed or deleted, and an existing Flint save is replaced only if the WAFlash one is further along. The format and the rules are in [`loader/WAFLASH-SAVES.md`](../loader/WAFLASH-SAVES.md).

`FlintPlayer.shared_object_key(movieUrl, name, localPath)` returns the key Flint would use, if you need to read or write saves from the page.

## Links

When a movie calls `getURL` or `navigateToURL`, Flint opens `http:` and `https:` URLs in a new tab (with `noopener`) and ignores every other scheme. Old games often link to sites that no longer exist; the `links` option sends a known URL somewhere else instead, opened in the top window:

```js
mount(el, {
  swf: "fancypants.swf",
  links: {
    "http://armorgames.com/play/301/fancy-pants-adventures": "https://example.com/#fancy-pants-1",
  },
});
```

## Network requests from the movie

Movies load files with `loadMovie`, `LoadVars`, `XML.load`, `Loader`, `URLLoader` and similar. Flint resolves these against the movie's URL and fetches them from any origin, subject to the browser's CORS rules; there are no cross-domain policy files. The requests are sent without the site's cookies, so a movie cannot act as the signed-in user, and `http:` URLs are fetched over `https:` on an `https:` page.

## Using the engine without the loader

`flint.js` is the supported way to embed Flint, but the engine can be driven directly, as the dev viewer does:

```js
import init, { FlintPlayer } from "./flint-full.js";

await init();
const player = new FlintPlayer(canvas, { movieUrl, params, links, fontBase });
player.load("/games/my-game.swf");
```

`FlintPlayer` methods: `load(url)`, `play()`, `pause()`, `step()`, `set_quality(0|1|2)`, `set_muted(bool)`, `resume_audio()`, `stats()` (`{ frame, framesLoaded, nodes, draws, bytesIn, firstFrameMs }`), `destroy()`, and `begin_load(url)` / `push_bytes(bytes)` / `finish_load()` to feed bytes you fetched yourself. Without the loader there is no shell, no engine choice and no WAFlash import, and the default `fontBase` is `/assets/fonts/` on the page's origin.
