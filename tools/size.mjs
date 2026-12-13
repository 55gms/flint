// Measure the .wasm and its JS glue together. The combined player has a
// 1.5 MB brotli budget and the AVM1-only player has a 0.8 MB budget.
//
//   node tools/size.mjs [--avm1] [--dir web/pkg]
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const avm1 = process.argv.includes("--avm1");
const dir = process.argv.indexOf("--dir");
const pkg = path.resolve(root, dir >= 0 ? process.argv[dir + 1] : avm1 ? "web/pkg-avm1" : "web/pkg");
const LIMIT = avm1 ? 800000 : 1500000;

const files = fs.existsSync(pkg) ? fs.readdirSync(pkg).filter((f) => /\.(wasm|js)$/.test(f)) : [];
if (!files.some((f) => f.endsWith(".wasm")) || !files.some((f) => f.endsWith(".js"))) {
  console.error(`missing wasm or JS glue in ${pkg}`);
  process.exit(2);
}
const kb = (n) => `${(n / 1024).toFixed(1)} KiB`.padStart(12);
const total = { raw: 0, gzip: 0, brotli: 0 };
console.log(`${"file".padEnd(28)}${"raw".padStart(12)}${"gzip".padStart(12)}${"brotli".padStart(12)}`);
for (const f of files.sort()) {
  const b = fs.readFileSync(path.join(pkg, f));
  const s = {
    raw: b.length,
    gzip: zlib.gzipSync(b, { level: 9 }).length,
    brotli: zlib.brotliCompressSync(b, { params: { [zlib.constants.BROTLI_PARAM_QUALITY]: 11 } }).length,
  };
  for (const k in total) total[k] += s[k];
  console.log(`${f.padEnd(28)}${kb(s.raw)}${kb(s.gzip)}${kb(s.brotli)}`);
}
console.log(`${"total".padEnd(28)}${kb(total.raw)}${kb(total.gzip)}${kb(total.brotli)}`);
console.log(`brotli ${total.brotli} bytes (${(total.brotli / 1e6).toFixed(3)} MB), limit ${LIMIT / 1e6} MB`);
if (total.brotli > LIMIT) {
  console.error(`over the ${LIMIT / 1e6} MB brotli limit`);
  process.exit(1);
}
if (!avm1 && total.brotli > 1.2e6) console.warn("warning: over 1.2 MB brotli");
