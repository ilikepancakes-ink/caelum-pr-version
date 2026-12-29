#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.
"""Lists the models message translation downloads, with their hashes, in
crates/caelum-translate/models.json.

    scripts/translation-models.py    # to take up newer models

They are those of Firefox Translations (MPL-2.0), from the catalog Mozilla
publishes. The apps have the list built in and only take files that match it,
so what they run changes only along with this file.
"""

import gzip
import hashlib
import json
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LIST = ROOT / "crates/caelum-translate/models.json"
CATALOG = (
    "https://storage.googleapis.com/"
    "moz-fx-translations-data--303e-prod-translations-data/db/models.json"
)
# Of a pair's models, the first of these: small enough for a phone.
SIZES = ["base-memory", "tiny", "base"]
# Not told apart from others by the app, or without a use there.
LEFT_OUT = {"nn", "no", "zh_hant"}
FILES = {
    "model": "model",
    "lexicalShortlist": "shortlist",
    "vocab": "vocab",
    "srcVocab": "source_vocab",
    "trgVocab": "target_vocab",
}


def best(models):
    """The model to use of those there are for a pair of languages."""

    def rank(model):
        status = model["releaseStatus"] or ""
        released = status.startswith("Release") and "Desktop" not in status
        return (not released, SIZES.index(model["architecture"]))

    return min((m for m in models if m["architecture"] in SIZES), key=rank, default=None)


def describe(base, path):
    """A file's path, the size of its download and the hash of its content."""
    with urllib.request.urlopen(f"{base}/{path}", timeout=60) as answer:
        packed = answer.read()
    content = gzip.decompress(packed)
    return {
        "path": path,
        "download": len(packed),
        "sha256": hashlib.sha256(content).hexdigest(),
    }


def main():
    with urllib.request.urlopen(CATALOG, timeout=60) as answer:
        catalog = json.load(answer)
    base = catalog["baseUrl"]
    chosen = {}
    for pair, models in catalog["models"].items():
        if LEFT_OUT & set(pair.split("-")):
            continue
        if model := best(models):
            chosen[pair] = model

    def of_pair(item):
        pair, model = item
        files = {
            FILES[kind]: describe(base, file["path"])
            for kind, file in model["files"].items()
            if kind in FILES
        }
        expected = model["files"]["model"].get("uncompressedHash")
        if expected not in (None, files["model"]["sha256"]):
            raise SystemExit(f"{pair}: the model is not the one in the catalog")
        return pair, files

    with ThreadPoolExecutor(8) as pool:
        models = dict(sorted(pool.map(of_pair, chosen.items())))
    listed = {"base": base, "models": models}
    LIST.write_text(json.dumps(listed, indent=1) + "\n")
    print(f"{len(models)} models")


if __name__ == "__main__":
    main()
