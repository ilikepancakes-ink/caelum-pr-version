#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.
"""Checks that commits are signed off, as CONTRIBUTING.md asks (see DCO).

    scripts/check-signoff.py [range]    # origin/main..HEAD unless given

Each commit needs a `Signed-off-by: Name <address>` line at the end of its
message, with the address of its author, or of its committer when they pass on
someone else's work. Merge commits need none.
"""

import re
import subprocess
import sys

FORMAT = "%h%x00%s%x00%ae%x00%ce%x00%(trailers:key=Signed-off-by,valueonly,unfold)"
SIGNER = re.compile(r"\S.*<([^<>\s]+)>")


def commits(revisions):
    log = subprocess.run(
        ["git", "log", "-z", "--reverse", "--no-merges", f"--format={FORMAT}"]
        + ["--end-of-options", revisions, "--"],
        check=True,
        stdout=subprocess.PIPE,
    ).stdout.decode(errors="replace")
    fields = log.split("\0")
    return [fields[i : i + 5] for i in range(0, len(fields) - 4, 5)]


def signed_off(author, committer, trailers):
    signers = {
        match[1].casefold()
        for line in trailers.splitlines()
        if (match := SIGNER.fullmatch(line.strip()))
    }
    return bool(signers & {author.casefold(), committer.casefold()})


def main():
    if len(sys.argv) > 2:
        sys.exit(__doc__)
    revisions = sys.argv[1] if len(sys.argv) == 2 else "origin/main..HEAD"
    try:
        found = commits(revisions)
    except subprocess.CalledProcessError as error:
        sys.exit(error.returncode)
    missing = [
        f"{commit} {subject}: no Signed-off-by line with the address {author}"
        for commit, subject, author, committer, trailers in found
        if not signed_off(author, committer, trailers)
    ]
    if missing:
        print("\n".join(missing), file=sys.stderr)
        sys.exit(
            "\nRead DCO, then sign off your last commit with `git commit --amend"
            " --signoff --no-edit`,\nor all those of a branch with"
            " `git rebase --signoff origin/main`, and push with --force-with-lease."
        )
    print(f"signed off: {len(found)} commit(s)")


if __name__ == "__main__":
    main()
