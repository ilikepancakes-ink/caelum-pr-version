# Contributing to Caelum

Bug reports, fixes and improvements to Anemo, Vireo and the code they share
are welcome.

## Reporting a bug

Open an [issue](https://github.com/caelum-im/caelum/issues) that says which app
and version it is, on which platform, what you did, what happened and what you
expected. Look through the known limitations first: those of
[both apps](README.md#known-limitations), and those in the README of
[Anemo](apps/anemo/README.md) or [Vireo](apps/vireo/README.md). Leave
passwords, tokens, keys and private messages out of logs and screenshots.

## Making a change

For anything large, open an issue first, so that we can agree on it before you
put work into it.

The README says how to [build the apps](README.md#building), how the
[project is laid out](README.md#project-layout) and how to
[run the checks and tests](README.md#development). Besides those:

- Keep each protocol in its own app's code. Shared crates name neither app;
  they ask `caelum_core::app()`.
- Add or update tests for what you change where you can, and the README where
  it describes it.
- If your change affects what an app supports of its protocol, update the
  compatibility list in the same pull request:
  [Matrix](docs/MATRIX-COMPATIBILITY.md) for Anemo, or
  [XMPP](docs/XMPP-COMPATIBILITY.md) together with
  [`vireo.doap`](apps/vireo/vireo.doap) for Vireo.
- After changing dependencies, `Cargo.lock` included, run `scripts/licenses.py`
  to update the licenses the apps show.
- Change vendored crates as described under
  [Vendored crates](README.md#vendored-crates).

Before you open a pull request, run at least:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

`git config core.hooksPath scripts/hooks` makes Git run the first two before
each push.

Keep a pull request to one subject, and say in it what you tested and on which
platforms. Commit messages follow
[Conventional Commits](https://www.conventionalcommits.org/), such as
`fix(xmpp): keep the order of messages after reconnecting`. Remove any
`Co-authored-by` lines that credit an AI from them before you submit. Each
commit also has to be [signed off](#signing-off-your-commits).

## License of contributions

Caelum is licensed under the
[GNU Affero General Public License v3.0 or later](LICENSE), with the
[App Store Distribution Exception](LICENSE-EXCEPTION.md) as an additional
permission. The exception covers only material whose copyright holders have
granted it, so every contribution has to come with it.

By submitting a contribution, you agree to license it under the AGPL, version 3
or later, and grant the additional permission in `LICENSE-EXCEPTION.md` for it.
You also confirm that you have the right to do so, because you wrote it or
because its copyright holders allow it. You keep the copyright to your work.
Signing off your commits, as described below, puts this on record.

Say so in the pull request if it contains code or other material by someone
else, with its source and license. Changes to vendored third-party code, such
as the crates in `patches/`, are also licensed under that code's own license.

### Signing off your commits

Every commit in a pull request needs a line at the end of its message in which
you certify the [Developer Certificate of Origin](DCO) for it. Read it first: it
is short, and says that you wrote the change or may otherwise submit it under
the project's license. For Caelum, that license is the AGPL, version 3 or
later, together with the additional permission in `LICENSE-EXCEPTION.md`, also
where a file has no header that says so.

`git commit -s` adds the line, from your `user.name` and `user.email`:

```
Signed-off-by: Your Name <you@example.org>
```

- Use a name you are known by. It need not be your legal name.
- The address has to be the one you commit with. Both stay public in the
  history for good; GitHub's `noreply` address will do if you want to keep
  yours private.
- Only sign off for yourself. A tool, an AI included, can't certify anything:
  if one helped you, the sign-off is still yours, for all of the change.
- If you pass on someone else's commit, keep their name as its author and their
  sign-off, and add your own.
- Signing a commit with an SSH or GPG key does not replace this.

If you forgot, `git commit --amend --signoff --no-edit` adds it to your last
commit, and `git rebase --signoff origin/main` to all those of your branch.
`scripts/check-signoff.py` checks them, as CI does.

### File headers

Start new Rust, Java, Python and shell files with this header, in the comment style
of the language:

```rust
// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.
```
