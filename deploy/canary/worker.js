// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

// Serves the WebAssembly modules, which prepare.js compressed. Only code can
// tell Cloudflare that they are: with the header in a _headers file, it
// compresses them once more. All other files are served without this.
export default {
  async fetch(request, env) {
    const asset = await env.ASSETS.fetch(request);
    if (asset.status !== 200) return asset;
    const headers = new Headers(asset.headers);
    headers.set("Content-Encoding", "br");
    return new Response(asset.body, { headers, encodeBody: "manual" });
  },
};
