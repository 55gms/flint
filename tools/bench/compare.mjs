// Compares Flint's captures with the reference player's.
//
//   node tools/bench/compare.mjs --at <ms> [--game <id>] [--tolerance 2] [--out bench/out]
//
// Runs pixelmatch (threshold 0.1) on <out>/flint/<id>/<ms>.png against the
// reference capture, writes <out>/diff/<id>/<ms>.png and the table
// <out>/compare.md: game, mismatched-pixel percentage, pass/fail. Games
// whose frame depends on scripts (from `flint-census frame1`, written to
// <out>/scripts.json) are marked; until plan 3 they are expected to differ.
//
//   node tools/bench/compare.mjs --sheet [--game <id>] [--tolerance 10]
//
// compares library contact sheets cell by cell (Flint's sheet.html against
// Ruffle drawing the page SWFs), writes <out>/sheet-compare.md with each
// cell over the tolerance, and for each such character a crop with Flint's
// three cells over Ruffle's at <out>/sheet/flagged/<id>/<page>-<char>.png.
//
//   node tools/bench/compare.mjs --checkpoints [--game <id|avm1|avm2|all>] [--scripts dir]
//
// compares the checkpoints play.mjs captured (<out>/<player>/<id>/cp<n>.png)
// and writes <out>/compare.md with one row per (game, checkpoint). A row
// passes when it is within the script's tolerance (default 2%) and the
// Flint run had no errors (<out>/flint/<id>/errors.json).
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import pixelmatch from "pixelmatch";
import { PNG } from "pngjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
function arg(name, def) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : def;
}
const at = arg("at", "1500");
const sheetMode = process.argv.includes("--sheet");
const game = arg("game");
const tolerance = Number(arg("tolerance", sheetMode ? "10" : "2"));
const out = path.resolve(root, arg("out", "bench/out"));

const manifest = JSON.parse(fs.readFileSync(path.join(root, "corpus/manifest.json"), "utf8"));
const byVm = game === "avm1" || game === "avm2";
const only = game && !byVm && game !== "all" ? new Set(game.split(",")) : null;
const census = JSON.parse(fs.readFileSync(path.join(root, "census/census.json"), "utf8"));
const avm = new Map(census.games.map((g) => [g.id, g.avm]));
const games = manifest.filter((g) => g.status === "ok" && (!only || only.has(g.id)) && (!byVm || avm.get(g.id) === game));
const refPlayer = (p) => (p === "waflash" ? "waflash" : "ruffle");

const read = (f) => (fs.existsSync(f) ? PNG.sync.read(fs.readFileSync(f)) : null);
const why = (f) => {
  const e = f.replace(/\.png$/, ".error.txt");
  return fs.existsSync(e) ? fs.readFileSync(e, "utf8").split("\n")[0] : "no capture";
};

if (sheetMode) {
  compareSheets();
  process.exit(0);
}
if (process.argv.includes("--checkpoints")) {
  compareCheckpoints();
  process.exit(0);
}

const scriptsFile = path.join(out, "scripts.json");
const scripts = fs.existsSync(scriptsFile) ? JSON.parse(fs.readFileSync(scriptsFile, "utf8")) : {};
const rows = [];
let pass = 0;
let mustPass = 0;
let mustFail = 0;
for (const g of games) {
  const ref = refPlayer(g.player);
  const fa = path.join(out, "flint", g.id, `${at}.png`);
  const fb = path.join(out, ref, g.id, `${at}.png`);
  const a = read(fa);
  const b = read(fb);
  let pct = null;
  let note = "";
  if (!a) note = `flint: ${why(fa)}`;
  else if (!b) note = `${ref}: ${why(fb)}`;
  else if (a.width !== b.width || a.height !== b.height) note = `size ${a.width}x${a.height} vs ${b.width}x${b.height}`;
  else {
    const diff = new PNG({ width: a.width, height: a.height });
    const n = pixelmatch(a.data, b.data, diff.data, a.width, a.height, { threshold: 0.1 });
    pct = (100 * n) / (a.width * a.height);
    fs.mkdirSync(path.join(out, "diff", g.id), { recursive: true });
    fs.writeFileSync(path.join(out, "diff", g.id, `${at}.png`), PNG.sync.write(diff));
  }
  const ok = pct !== null && pct <= tolerance;
  if (ok) pass++;
  const why = scripts[g.id] || [];
  if (!why.length) {
    mustPass++;
    if (!ok) mustFail++;
  }
  const dep = why.length ? why.join(", ") : "none";
  rows.push(`| ${g.id} | ${ref} | ${pct === null ? "-" : pct.toFixed(2)} | ${ok ? "pass" : "fail"} | ${dep} | ${note.replace(/\|/g, "\\|")} |`);
}

const md = [
  `# Flint vs reference at ${at} ms`,
  "",
  `${pass} of ${games.length} pass at ${tolerance}% mismatched pixels (pixelmatch threshold 0.1).`,
  "",
  `Scripts decide the frame shown at ${at} ms in ${games.length - mustPass} games ("scripts" column, from`,
  "`flint-census frame1`: AS3, DoInitAction, or DoAction and clip actions on the frames reached by then);",
  "they are expected to differ until plan 3. " +
    (mustPass ? `${mustPass - mustFail} of the other ${mustPass} pass.` : "No game is free of them, so the contact sheets are the rendering check."),
  "",
  "| game | reference | mismatch % | result | scripts | note |",
  "| --- | --- | --- | --- | --- | --- |",
  ...rows,
  "",
].join("\n");
fs.mkdirSync(out, { recursive: true });
fs.writeFileSync(path.join(out, "compare.md"), md);
console.log(`${pass}/${games.length} pass; wrote ${path.relative(root, path.join(out, "compare.md"))}`);

function compareSheets() {
  const lines = [];
  const summary = [];
  let total = 0;
  let flaggedTotal = 0;
  const flagDir = path.join(out, "sheet", "flagged");
  fs.rmSync(flagDir, { recursive: true, force: true });
  for (const g of games) {
    const index = path.join(out, "sheets", g.id, "index.json");
    if (!fs.existsSync(index)) continue;
    const { cell, pages } = JSON.parse(fs.readFileSync(index, "utf8"));
    let flagged = 0;
    let cells = 0;
    let missing = 0;
    for (let p = 0; p < pages.length; p++) {
      const a = read(path.join(out, "sheet", "flint", g.id, `${p}.png`));
      const b = read(path.join(out, "sheet", "ruffle", g.id, `${p}.png`));
      if (!a || !b) {
        missing++;
        continue;
      }
      const bad = new Map();
      for (const c of pages[p]) {
        cells++;
        const ca = crop(a, c.x, c.y, cell, cell);
        const cb = crop(b, c.x, c.y, cell, cell);
        const n = pixelmatch(ca.data, cb.data, null, cell, cell, { threshold: 0.1 });
        const pct = (100 * n) / (cell * cell);
        if (pct > tolerance) {
          flagged++;
          const key = `${c.id}:${c.ratio}`;
          if (!bad.has(key)) bad.set(key, { c, worst: 0, scales: [] });
          const e = bad.get(key);
          e.worst = Math.max(e.worst, pct);
          e.scales.push(`x${c.scale} ${pct.toFixed(1)}%`);
        }
      }
      for (const { c, scales } of bad.values()) {
        const group = pages[p].filter((d) => d.id === c.id && d.ratio === c.ratio);
        const file = path.join(flagDir, g.id, `${p}-${c.id}${c.kind === "morph" ? "-r" + c.ratio : ""}.png`);
        fs.mkdirSync(path.dirname(file), { recursive: true });
        fs.writeFileSync(file, PNG.sync.write(sideBySide(a, b, group, cell)));
        lines.push(`| ${g.id} | ${p} | ${c.id} | ${c.kind}${c.kind === "morph" ? " r" + c.ratio : ""} | ${scales.join(", ")} |`);
      }
    }
    total += cells;
    flaggedTotal += flagged;
    console.log(`${g.id}: ${flagged}/${cells} cells over ${tolerance}%`);
    summary.push(`| ${g.id} | ${pages.length} | ${cells} | ${flagged} | ${missing ? missing + " pages not captured" : ""} |`);
  }
  const md = [
    "# Library contact sheets: Flint vs Ruffle",
    "",
    `${flaggedTotal} of ${total} cells differ by more than ${tolerance}% of their pixels (pixelmatch threshold 0.1).`,
    "Crops (Flint's cells on top, Ruffle's below, x2) are in `sheet/flagged/<game>/`.",
    "",
    "| game | pages | cells | over tolerance | note |",
    "| --- | --- | --- | --- | --- |",
    ...summary,
    "",
    "| game | page | character | kind | cells over tolerance |",
    "| --- | --- | --- | --- | --- |",
    ...lines,
    "",
  ].join("\n");
  fs.writeFileSync(path.join(out, "sheet-compare.md"), md);
  console.log(`${flaggedTotal}/${total} cells over ${tolerance}%; wrote ${path.relative(root, path.join(out, "sheet-compare.md"))}`);
}

/** A w x h RGBA region as a plain buffer (a PNG object per cell piles up
 *  stream state until the loop yields, and runs out of heap). */
function crop(img, x, y, w, h) {
  const o = { width: w, height: h, data: Buffer.allocUnsafe(w * h * 4) };
  for (let j = 0; j < h; j++) {
    const s = ((y + j) * img.width + x) * 4;
    img.data.copy(o.data, j * w * 4, s, s + w * 4);
  }
  return o;
}

/** The item's cells from Flint (top row) and Ruffle (bottom row), x2. */
function sideBySide(a, b, group, cell) {
  const z = 2;
  const W = group.length * (cell * z + 4);
  const o = new PNG({ width: W, height: 2 * cell * z + 4 });
  o.data.fill(255);
  group.forEach((c, k) => {
    [a, b].forEach((img, row) => {
      for (let y = 0; y < cell * z; y++)
        for (let x = 0; x < cell * z; x++) {
          const s = ((c.y + (y >> 1)) * img.width + c.x + (x >> 1)) * 4;
          const d = ((row * (cell * z + 4) + y) * W + k * (cell * z + 4) + x) * 4;
          img.data.copy(o.data, d, s, s + 4);
        }
    });
  });
  return o;
}

function compareCheckpoints() {
  const scriptsDir = path.resolve(root, arg("scripts", "tools/bench/scripts"));
  const rows = [];
  const missing = [];
  let pass = 0;
  let total = 0;
  for (const g of games) {
    const sf = path.join(scriptsDir, `${g.id}.json`);
    if (!fs.existsSync(sf)) {
      missing.push(g.id);
      continue;
    }
    const script = JSON.parse(fs.readFileSync(sf, "utf8"));
    const tol = script.tolerance ?? 2;
    const ref = refPlayer(script.player ?? g.player);
    const ef = path.join(out, "flint", g.id, "errors.json");
    const errs = fs.existsSync(ef) ? JSON.parse(fs.readFileSync(ef, "utf8")) : null;
    const errCount = errs ? errs.flint.length + errs.page.length + errs.console.length : null;
    const errNote = errs === null ? "flint: not played" : errCount ? `flint errors: ${[...errs.flint.map((e) => e.kind || e.message), ...errs.page, ...errs.console][0]}` : "";
    let memoryNote = "";
    if (avm.get(g.id) === "avm2") {
      const file = path.join(out, "flint", g.id, "memory.json");
      const { minute, end } = fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, "utf8")) : {};
      if (minute?.t !== 60000 || !(end?.t >= 300000)) memoryNote = "five-minute memory samples missing";
      else {
        for (const key of ["jsHeapBytes", "wasmBytes"]) {
          if (!(minute[key] > 0 && end[key] > 0)) memoryNote = `missing ${key}`;
          else if (end[key] > minute[key] * 1.5) memoryNote = `${key} grew ${(end[key] / minute[key]).toFixed(2)}×`;
          if (memoryNote) break;
        }
      }
    }
    script.checkpoints.forEach((t, i) => {
      const n = i + 1;
      total++;
      const fa = path.join(out, "flint", g.id, `cp${n}.png`);
      const fb = path.join(out, ref, g.id, `cp${n}.png`);
      const a = read(fa);
      const b = read(fb);
      let pct = null;
      let note = errNote;
      if (!a) note = "flint: no capture";
      else if (!b) note = `${ref}: no capture`;
      else if (a.width !== b.width || a.height !== b.height) note = `size ${a.width}x${a.height} vs ${b.width}x${b.height}`;
      else {
        const diff = new PNG({ width: a.width, height: a.height });
        const px = pixelmatch(a.data, b.data, diff.data, a.width, a.height, { threshold: 0.1 });
        pct = (100 * px) / (a.width * a.height);
        fs.mkdirSync(path.join(out, "diff", g.id), { recursive: true });
        fs.writeFileSync(path.join(out, "diff", g.id, `cp${n}.png`), PNG.sync.write(diff));
      }
      if (memoryNote) note = [note, memoryNote].filter(Boolean).join(", ");
      const ok = pct !== null && pct <= tol && errCount === 0 && !memoryNote;
      if (ok) pass++;
      rows.push(`| ${g.id} | ${n} | ${t} | ${ref} | ${pct === null ? "-" : pct.toFixed(2)} | ${tol} | ${ok ? "pass" : "fail"} | ${note.replace(/\|/g, "\\|")} |`);
    });
  }
  const md = [
    "# Flint vs reference at recorded checkpoints",
    "",
    `${pass} of ${total} checkpoints pass (pixelmatch threshold 0.1, each game's tolerance; a Flint run with errors fails).`,
    "",
    "| game | checkpoint | ms | reference | mismatch % | tolerance % | result | note |",
    "| --- | --- | --- | --- | --- | --- | --- | --- |",
    ...rows,
    "",
    missing.length ? `No script yet (needs a recording): ${missing.join(", ")}.` : "",
    "",
  ].join("\n");
  fs.mkdirSync(out, { recursive: true });
  fs.writeFileSync(path.join(out, "compare.md"), md);
  console.log(`${pass}/${total} checkpoints pass; ${missing.length} games without a script; wrote ${path.relative(root, path.join(out, "compare.md"))}`);
}
