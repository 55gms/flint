// Builds bench/REPORT.md from checkpoint comparisons, perf JSONs, engine size
// checks and bench/PLAYTHROUGH.md (Plan 6 Task 2). Exits 1 if any launch-gate
// condition fails.
//
//   node tools/bench/report.mjs [--perf bench/perf] [--compare bench/out/compare.md] [--out bench/REPORT.md]
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

function arg(name, def) {
  const i = process.argv.indexOf(`--${name}`);
  return i >= 0 ? process.argv[i + 1] : def;
}

const perfDir = path.resolve(root, arg("perf", "bench/perf"));
const comparePath = path.resolve(root, arg("compare", "bench/out/compare.md"));
const playthroughPath = path.resolve(root, arg("playthrough", "bench/PLAYTHROUGH.md"));
const outPath = path.resolve(root, arg("out", "bench/REPORT.md"));

const manifest = JSON.parse(fs.readFileSync(path.join(root, "corpus/manifest.json"), "utf8"));
const games = manifest.filter((g) => g.status === "ok").sort((a, b) => a.id.localeCompare(b.id));

function brotliDir(dir, filter) {
  if (!fs.existsSync(dir)) return null;
  let total = 0;
  for (const f of fs.readdirSync(dir)) {
    if (!filter(f)) continue;
    const buf = fs.readFileSync(path.join(dir, f));
    total += zlib.brotliCompressSync(buf, { params: { [zlib.constants.BROTLI_PARAM_QUALITY]: 11 } }).length;
  }
  return total;
}

function readJson(p) {
  if (!fs.existsSync(p)) return null;
  try {
    return JSON.parse(fs.readFileSync(p, "utf8"));
  } catch {
    return null;
  }
}

function parseCompare(mdPath) {
  const map = new Map();
  if (!fs.existsSync(mdPath)) return map;
  for (const line of fs.readFileSync(mdPath, "utf8").split(/\r?\n/)) {
    if (!line.startsWith("|")) continue;
    const cols = line.split("|").map((s) => s.trim()).filter(Boolean);
    if (cols.length < 3 || cols[0] === "game" || cols[0].startsWith("---")) continue;
    const id = cols[0].replace(/`/g, "");
    const ok = /\bpass\b/i.test(line) && !/\bfail\b/i.test(line);
    const prev = map.get(id);
    map.set(id, prev === undefined ? ok : prev && ok);
  }
  return map;
}

function parsePlaythrough(mdPath) {
  const map = new Map();
  if (!fs.existsSync(mdPath)) return map;
  for (const line of fs.readFileSync(mdPath, "utf8").split(/\r?\n/)) {
    const m = /^- \[([ xX])\] ([^:]+):/.exec(line);
    if (m) map.set(m[2].trim(), m[1].toLowerCase() === "x");
  }
  return map;
}

function pctDelta(flint, ref, higherIsBetter) {
  if (flint == null || ref == null || ref === 0) return null;
  return higherIsBetter ? ((flint - ref) / ref) * 100 : ((ref - flint) / ref) * 100;
}

function fmtDelta(d) {
  if (d == null) return "—";
  const sign = d >= 0 ? "+" : "";
  return `${sign}${d.toFixed(1)}%`;
}

function median(vals) {
  const arr = vals.filter((v) => typeof v === "number" && Number.isFinite(v)).sort((a, b) => a - b);
  if (!arr.length) return null;
  const mid = Math.floor(arr.length / 2);
  return arr.length % 2 ? arr[mid] : (arr[mid - 1] + arr[mid]) / 2;
}

const fullBr = brotliDir(path.join(root, "web/pkg"), (f) => /\.(wasm|js)$/.test(f));
const avm1Br = brotliDir(path.join(root, "web/pkg-avm1"), (f) => /\.(wasm|js)$/.test(f));
const loaderPath = path.join(root, "loader/dist/flint.js");
const loaderBr = fs.existsSync(loaderPath)
  ? zlib.brotliCompressSync(fs.readFileSync(loaderPath), { params: { [zlib.constants.BROTLI_PARAM_QUALITY]: 11 } }).length
  : null;

const sizeGateOk =
  fullBr != null && fullBr <= 1500000 &&
  avm1Br != null && avm1Br <= 800000 &&
  loaderBr != null && loaderBr <= 15000;

// The Ruffle that 55GMS pins, as perf.mjs cached it.
function findRuffle(dir) {
  if (!fs.existsSync(dir)) return null;
  const file = fs.readdirSync(dir, { recursive: true }).find((f) => path.basename(f) === "ruffle.js");
  if (!file) return null;
  const at = path.dirname(path.join(dir, file));
  return fs.readdirSync(at).some((f) => f.endsWith(".wasm")) ? at : null;
}
const ruffleDir = findRuffle(path.join(root, "bench/.cdn"));
const ruffleBr = ruffleDir && brotliDir(ruffleDir, (f) => f === "ruffle.js" || f.endsWith(".wasm"));

const compareMap = parseCompare(comparePath);
const playMap = parsePlaythrough(playthroughPath);

const failures = [];
if (!sizeGateOk) failures.push("size gate failed or build artifacts missing");
if (ruffleBr == null) failures.push("Ruffle's size is unknown: run perf.mjs on a game whose page uses the pinned Ruffle");
else if (Math.max(fullBr, avm1Br, loaderBr) >= ruffleBr) failures.push("Flint is not smaller than Ruffle");

const metricDeltas = {
  normal: { ttff: [], fps_avg: [], fps_p1: [], mem: [], bytes: [] },
  chromebook: { ttff: [], fps_avg: [], fps_p1: [], mem: [], bytes: [] },
};

let passingGames = 0;
const tableRows = [];

for (const g of games) {
  const playOk = playMap.get(g.id) === true;
  // A game without a recording passes on its hand playthrough (owner, 2026-12-12).
  const recorded = fs.existsSync(path.join(root, "tools/bench/scripts", `${g.id}.json`));
  const cmpOk = recorded ? compareMap.get(g.id) === true : playOk;
  let perfOk = true;

  const cells = [];
  for (const prof of ["normal", "chromebook"]) {
    const fl = readJson(path.join(perfDir, prof, "flint", `${g.id}.json`));
    const rf = readJson(path.join(perfDir, prof, "ref", `${g.id}.json`));
    if (!fl || !rf || fl.failed) {
      perfOk = false;
      cells.push("—", "—", "—", "—", "—");
      continue;
    }
    const dTtff = pctDelta(fl.ttff_ms, rf.ttff_ms, false);
    const dAvg = pctDelta(fl.fps_avg, rf.fps_avg, true);
    const dP1 = pctDelta(fl.fps_p1, rf.fps_p1, true);
    const dMem = pctDelta(fl.mem_peak_mb, rf.mem_peak_mb, false);
    const dBytes = pctDelta(fl.bytes_before_ff, rf.bytes_before_ff, false);
    if (dTtff != null) metricDeltas[prof].ttff.push(dTtff);
    if (dAvg != null) metricDeltas[prof].fps_avg.push(dAvg);
    if (dP1 != null) metricDeltas[prof].fps_p1.push(dP1);
    if (dMem != null) metricDeltas[prof].mem.push(dMem);
    if (dBytes != null) metricDeltas[prof].bytes.push(dBytes);

    // No worse than 5% on any metric (positive delta = Flint better).
    for (const d of [dTtff, dAvg, dP1, dMem, dBytes]) {
      if (d == null || d < -5) perfOk = false;
    }
    cells.push(
      `${fl.ttff_ms ?? "—"} / ${rf.ttff_ms ?? "—"} (${fmtDelta(dTtff)})`,
      `${fl.fps_avg ?? "—"} / ${rf.fps_avg ?? "—"} (${fmtDelta(dAvg)})`,
      `${fl.fps_p1 ?? "—"} / ${rf.fps_p1 ?? "—"} (${fmtDelta(dP1)})`,
      `${fl.mem_peak_mb ?? "—"} / ${rf.mem_peak_mb ?? "—"} (${fmtDelta(dMem)})`,
      `${fl.bytes_before_ff ?? "—"} / ${rf.bytes_before_ff ?? "—"} (${fmtDelta(dBytes)})`
    );
  }

  const rowPass = cmpOk && perfOk && playOk;
  if (rowPass) passingGames++;
  else {
    const why = [];
    if (recorded && !cmpOk) why.push("checkpoints");
    if (!perfOk) why.push("perf");
    if (!playOk) why.push("playthrough");
    failures.push(`${g.id}: ${why.join(", ")}`);
  }

  tableRows.push(
    `| \`${g.id}\` | ${recorded ? (cmpOk ? "✓" : "✗") : "by hand"} | ${playOk ? "✓" : "✗"} | ${cells.join(" | ")} |`
  );
}

// Launch gate on a Chromebook: the median game's first frame comes at least 25%
// sooner, and its 1%-low FPS is no worse (the old player often has no slow
// frames to improve on).
const medCbTtff = median(metricDeltas.chromebook.ttff);
const medCbP1 = median(metricDeltas.chromebook.fps_p1);
if (medCbTtff == null || medCbTtff < 25) failures.push(`median chromebook TTFF improvement ${fmtDelta(medCbTtff)} < +25%`);
if (medCbP1 == null || medCbP1 < 0) failures.push(`median chromebook 1%-low FPS ${fmtDelta(medCbP1)}: worse than the old player`);

const lines = [
  "# Flint Launch Report",
  "",
  `Games passing all gates: **${passingGames}/${games.length}**`,
  "",
  "## Engine size gate",
  "",
  "| Artifact | Brotli | Limit | Status |",
  "|---|---:|---:|---|",
  `| \`flint.wasm\` + glue | ${fullBr != null ? (fullBr / 1e6).toFixed(3) + " MB" : "missing"} | 1.500 MB | ${fullBr != null && fullBr <= 1500000 ? "✓" : "✗"} |`,
  `| \`flint-avm1.wasm\` + glue | ${avm1Br != null ? (avm1Br / 1e6).toFixed(3) + " MB" : "missing"} | 0.800 MB | ${avm1Br != null && avm1Br <= 800000 ? "✓" : "✗"} |`,
  `| \`flint.js\` (with shell CSS) | ${loaderBr != null ? (loaderBr / 1000).toFixed(2) + " KB" : "missing"} | 15.00 KB | ${loaderBr != null && loaderBr <= 15000 ? "✓" : "✗"} |`,
  `| pinned Ruffle | ${ruffleBr != null ? (ruffleBr / 1e6).toFixed(3) + " MB" : "unknown"} | | |`,
  "",
  "## Median improvements (Flint vs reference, positive = Flint better)",
  "",
  "| Profile | TTFF | Avg FPS | 1%-low FPS | Peak Mem | Bytes before FF |",
  "|---|---:|---:|---:|---:|---:|",
  ...["normal", "chromebook"].map((p) => {
    const m = metricDeltas[p];
    return `| ${p} | ${fmtDelta(median(m.ttff))} | ${fmtDelta(median(m.fps_avg))} | ${fmtDelta(median(m.fps_p1))} | ${fmtDelta(median(m.mem))} | ${fmtDelta(median(m.bytes))} |`;
  }),
  "",
  "## Per-game results",
  "",
  "| Game | Checkpoints | Playthrough | Normal TTFF | Normal FPS | Normal 1% | Normal Mem | Normal Bytes | CB TTFF | CB FPS | CB 1% | CB Mem | CB Bytes |",
  "|---|---|---|---|---|---|---|---|---|---|---|---|---|",
  ...tableRows,
  "",
  "Every metric reads Flint / old player (change). FPS is capped at the movie's frame rate. Games checked",
  "\"by hand\" have no recording, so their speed is measured on the opening screens only.",
  "",
  "## Open gate items",
  "",
  ...(failures.length ? failures.map((f) => `- ${f}`) : ["None."]),
  "",
];

fs.mkdirSync(path.dirname(outPath), { recursive: true });
fs.writeFileSync(outPath, lines.join("\n"));
console.log(`wrote ${outPath} (${passingGames}/${games.length} passing, ${failures.length} gate items open)`);
if (failures.length) {
  process.exit(1);
}
