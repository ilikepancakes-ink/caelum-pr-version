// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

// The Workers that serve the canary web builds from site/, one for each app.
// .github/workflows/canary.yml deploys them; see "Canary builds" in the README.
//
//   node prepare.js anemo && npx cf deploy --mode anemo
import { bindings, defineConfig } from "cf/config";

export default defineConfig(({ mode }) => {
  if (mode !== "anemo" && mode !== "vireo") {
    throw new Error("Say which app with --mode anemo or --mode vireo");
  }
  return {
    worker: {
      name: `caelum-canary-${mode}`,
      entrypoint: "./worker.js",
      compatibilityDate: "2026-12-27",
      assets: { runWorkerFirst: ["/*.wasm"] },
      env: { ASSETS: bindings.assets() },
      // As custom domains, they get certificates of their own: the zone's
      // covers only one level of subdomains.
      domains: [`canary.${mode}.caelum.im`],
    },
  };
});
