// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

// Copies an app's web build from target/web/<app> to site/, for Cloudflare to
// serve. It takes no file over 25 MiB, which Anemo's module is, so the
// WebAssembly modules are compressed. worker.js serves them.
//
//   node prepare.js anemo
import { cpSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { promisify } from "node:util";
import { brotliCompress, constants } from "node:zlib";

const app = process.argv[2];
if (app !== "anemo" && app !== "vireo") throw new Error("Usage: node prepare.js anemo|vireo");
const site = join(import.meta.dirname, "site");
rmSync(site, { recursive: true, force: true });
cpSync(join(import.meta.dirname, "../../target/web", app), site, { recursive: true });

// At once, as each takes up to a minute and a half on one core.
const modules = readdirSync(site).filter((name) => name.endsWith(".wasm"));
await Promise.all(modules.map(async (name) => {
  const module = readFileSync(join(site, name));
  const compressed = await promisify(brotliCompress)(module, {
    params: {
      [constants.BROTLI_PARAM_QUALITY]: constants.BROTLI_MAX_QUALITY,
      [constants.BROTLI_PARAM_LGWIN]: constants.BROTLI_MAX_WINDOW_BITS,
      [constants.BROTLI_PARAM_SIZE_HINT]: module.length,
    },
  });
  writeFileSync(join(site, name), compressed);
  console.log(`${name}: ${module.length} bytes, ${compressed.length} compressed`);
}));
