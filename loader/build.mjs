// Bundles and minifies loader/flint.js (with minified loader/shell.css inlined)
// into loader/dist/flint.js, and checks the 15 KB brotli budget.
//
//   node loader/build.mjs
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";
import { build, transform } from "esbuild";

const dir = path.dirname(fileURLToPath(import.meta.url));
const dist = path.join(dir, "dist");
const LIMIT = 15000;

fs.mkdirSync(dist, { recursive: true });

// Minify CSS first so it can be inlined cleanly into flint.js (and also written to dist/shell.css).
const rawCss = fs.readFileSync(path.join(dir, "shell.css"), "utf8");
const minCss = (await transform(rawCss, { loader: "css", minify: true })).code.trim();
fs.writeFileSync(path.join(dist, "shell.css"), minCss);

const cssInlinePlugin = {
  name: "inline-shell-css",
  setup(b) {
    b.onLoad({ filter: /flint\.js$/ }, (args) => {
      const src = fs.readFileSync(args.path, "utf8");
      const replaced = src.replace(
        '/* __FLINT_SHELL_CSS__ */ ""',
        JSON.stringify(minCss)
      );
      return { contents: replaced, loader: "js" };
    });
  },
};

await build({
  entryPoints: [path.join(dir, "flint.js")],
  outfile: path.join(dist, "flint.js"),
  bundle: true,
  minify: true,
  format: "esm",
  target: ["es2020"],
  plugins: [cssInlinePlugin],
});

const outPath = path.join(dist, "flint.js");
const buf = fs.readFileSync(outPath);
const gzip = zlib.gzipSync(buf, { level: 9 }).length;
const brotli = zlib.brotliCompressSync(buf, {
  params: { [zlib.constants.BROTLI_PARAM_QUALITY]: 11 },
}).length;

const kb = (n) => `${(n / 1024).toFixed(2)} KiB`.padStart(12);
console.log(`${"file".padEnd(24)}${"raw".padStart(12)}${"gzip".padStart(12)}${"brotli".padStart(12)}`);
console.log(`${"dist/flint.js".padEnd(24)}${kb(buf.length)}${kb(gzip)}${kb(brotli)}`);
console.log(`brotli ${brotli} bytes (${(brotli / 1000).toFixed(2)} KB), limit ${LIMIT / 1000} KB`);
if (brotli > LIMIT) {
  console.error(`over the ${LIMIT / 1000} KB brotli limit`);
  process.exit(1);
}
