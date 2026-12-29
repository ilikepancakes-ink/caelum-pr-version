#!/usr/bin/env python3
"""Rebuilds the crates in patches/ from their upstream release and our patch.

    scripts/vendor.py check [CRATE...]       # the trees are upstream plus the patch
    scripts/vendor.py apply [CRATE...]       # write the trees from upstream
    scripts/vendor.py diff  [CRATE...]       # write the patches from the trees
    scripts/vendor.py test  [CRATE...]       # run the crates' own unit tests
    scripts/vendor.py advisories [CRATE...]  # no upstream release has a known flaw

patches/CRATE/ is what Cargo builds. patches/CRATE.patch is every change Caelum
makes to it, and patches/upstream.json says where the original comes from and
which files are left out because Caelum does not build them.

To change a crate, edit its tree and run `diff`. To move to a new version, set
it in upstream.json (with the new checksum) and run `apply`: hunks that no
longer fit are reported, and nothing is written.

The crates are no members of the workspace, so `cargo test` there leaves their
tests out: `test` runs them on copies in target/patches. "test" in upstream.json
names the arguments and additional dependencies they need, or why they are
skipped. cargo-deny does not look at the crates either, as they do not come from
crates.io: `advisories` asks osv.dev, which has RustSec's too. "fixed" in
upstream.json lists the flaws that do not apply, and why.

README.caelum.md, which says why each patch exists, is ours and left alone.
"""

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PATCHES = ROOT / "patches"
OURS = "README.caelum.md"


def fetch(name, spec, work):
    """Downloads and unpacks the original crate, without the files left out."""
    if "version" in spec:
        version = spec["version"]
        url = f"https://static.crates.io/crates/{name}/{name}-{version}.crate"
    else:
        url = f"{spec['git']}/archive/{spec['rev']}.tar.gz"
    archive = work / "crate.tar.gz"
    request = urllib.request.Request(url, headers={"User-Agent": "vendor-script"})
    with urllib.request.urlopen(request, timeout=120) as response:
        archive.write_bytes(response.read())
    # GitHub may compress an archive differently one day, so those are
    # identified by the commit in their URL alone.
    if "sha256" in spec:
        found = hashlib.sha256(archive.read_bytes()).hexdigest()
        if found != spec["sha256"]:
            sys.exit(f"{name}: checksum is {found}, not {spec['sha256']}")
    unpacked = work / "unpacked"
    with tarfile.open(archive) as tar:
        tar.extractall(unpacked, filter="data")
    (tree,) = unpacked.iterdir()
    omit(tree, spec)
    return tree


def omit(tree, spec):
    keep = {tree / path for path in spec.get("keep", [])}
    for pattern in spec.get("omit", []):
        for path in sorted(tree.glob(pattern)):
            if path in keep or not path.exists():
                continue
            if path.is_dir():
                shutil.rmtree(path)
            else:
                path.unlink()


def files(tree):
    return {
        str(path.relative_to(tree))
        for path in tree.rglob("*")
        if path.is_file() and path.name != OURS
    }


def git(*args, cwd, ok=(0,)):
    result = subprocess.run(["git", *args], cwd=cwd, capture_output=True, check=False)
    if result.returncode not in ok:
        sys.exit(result.stderr.decode())
    return result.stdout


def patched(name, spec, work):
    """The original crate with our patch applied."""
    tree = fetch(name, spec, work)
    # A repository of its own, so that git does not look at Caelum's.
    git("init", "-q", cwd=tree)
    git("apply", "--whitespace=nowarn", str(PATCHES / f"{name}.patch"), cwd=tree)
    shutil.rmtree(tree / ".git")
    return tree


def check(name, spec, work):
    want = patched(name, spec, work)
    have = PATCHES / name
    both = files(want) | files(have)
    wrong = sorted(
        path
        for path in both
        if not (want / path).is_file()
        or not (have / path).is_file()
        or (want / path).read_bytes() != (have / path).read_bytes()
    )
    for path in wrong:
        print(f"{name}: patches/{name}/{path} is not upstream plus {name}.patch")
    return not wrong


def apply(name, spec, work):
    tree = patched(name, spec, work)
    target = PATCHES / name
    ours = target / OURS
    if ours.exists():
        shutil.copy(ours, tree / OURS)
    if target.exists():
        shutil.rmtree(target)
    shutil.copytree(tree, target)
    return True


def diff(name, spec, work):
    original = fetch(name, spec, work)
    pair = work / "pair"
    pair.mkdir()
    original.rename(pair / "a")
    shutil.copytree(PATCHES / name, pair / "b", ignore=shutil.ignore_patterns(OURS))
    # Exit code 1 only says that there are differences.
    out = git(
        "-c", "core.quotepath=off", "diff", "--no-index", "--no-prefix",
        "--no-color", "--no-ext-diff", "--no-renames", "--diff-algorithm=myers",
        "a", "b", cwd=pair, ok=(0, 1),
    )  # fmt: skip
    (PATCHES / f"{name}.patch").write_bytes(out)
    return True


def test(name, spec, work):
    """Runs the unit tests of a patched crate, beside the other patched ones."""
    options = spec.get("test", {})
    if "skip" in options:
        print(f"{name}: no tests, as {options['skip']}")
        return True
    # Always in the same place, so that Cargo builds only what changed.
    target = ROOT / "target" / "patches"
    copy = target / "src" / name
    shutil.rmtree(copy, ignore_errors=True)
    shutil.copytree(PATCHES / name, copy)
    # The versions the apps are built with. Cargo adds what only tests need.
    shutil.copy(ROOT / "Cargo.lock", copy)
    upstream = json.loads((PATCHES / "upstream.json").read_text())
    with (copy / "Cargo.toml").open("a") as manifest:
        for needed, version in options.get("needs", {}).items():
            manifest.write(f'\n[dev-dependencies.{needed}]\nversion = "{version}"\n')
        manifest.write("\n[workspace]\n\n[patch.crates-io]\n")
        for other in upstream:
            if other != name and "version" in upstream[other]:
                manifest.write(f"{other} = {{ path = {json.dumps(str(PATCHES / other))} }}\n")
    command = ["cargo", "test", "--lib", *options.get("args", [])]
    env = os.environ | {"CARGO_TARGET_DIR": str(target)}
    return subprocess.run(command, cwd=copy, env=env, check=False).returncode == 0


def advisories(name, spec, work):
    """Whether no flaw is known of the original release but those we fixed."""
    if "version" not in spec:
        print(f"{name}: from a repository, which has no advisories")
        return True
    package = {"name": name, "ecosystem": "crates.io"}
    request = urllib.request.Request(
        "https://api.osv.dev/v1/query",
        data=json.dumps({"package": package, "version": spec["version"]}).encode(),
        headers={"User-Agent": "vendor-script", "Content-Type": "application/json"},
    )
    with urllib.request.urlopen(request, timeout=60) as response:
        known = json.load(response).get("vulns", [])
    fixed = spec.get("fixed", {})
    good = True
    for flaw in known:
        # The same one can be listed by more than one database.
        if not fixed.keys() & {flaw["id"], *flaw.get("aliases", [])}:
            print(f"{name}: {flaw['id']}: {flaw.get('summary', 'no summary')}")
            good = False
    return good


def main():
    actions = {
        "check": check,
        "apply": apply,
        "diff": diff,
        "test": test,
        "advisories": advisories,
    }
    if len(sys.argv) < 2 or sys.argv[1] not in actions:
        sys.exit(__doc__)
    upstream = json.loads((PATCHES / "upstream.json").read_text())
    names = sys.argv[2:] or list(upstream)
    if unknown := [name for name in names if name not in upstream]:
        sys.exit(f"not in patches/upstream.json: {', '.join(unknown)}")
    good = True
    for name in names:
        with tempfile.TemporaryDirectory() as work:
            fine = actions[sys.argv[1]](name, upstream[name], Path(work))
        print(f"{name}: {'ok' if fine else 'FAILED'}")
        good &= fine
    sys.exit(not good)


if __name__ == "__main__":
    main()
