// Prints the raw, gzip and brotli size of Flint's web build (web/pkg: the
// .wasm and its JS glue). Exits 1 above 1.5 MB brotli; above 1.2 MB it
// warns, which at plan 2 means stop and ask.
//
//   node tools/size.mjs
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const pkg = path.join(root, "web/pkg");
const LIMIT = 1.5e6;
const WARN = 1.2e6;

if (!fs.existsSync(pkg)) {
  console.error("no web/pkg: run wasm-pack build crates/flint-web --target web --release --out-dir ../../web/pkg");
  process.exit(2);
}
const files = fs.readdirSync(pkg).filter((f) => f.endsWith(".wasm") || (f.endsWith(".js") && !f.endsWith(".d.ts")));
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
  console.error("over the 1.5 MB brotli limit");
  process.exit(1);
}
if (total.brotli > WARN) console.warn("warning: over 1.2 MB brotli");
