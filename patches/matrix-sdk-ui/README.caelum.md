# matrix-sdk-ui 0.21.0, patched for Caelum

Upstream: <https://github.com/matrix-org/matrix-rust-sdk> (`matrix-sdk-ui`,
Apache-2.0). The workspace uses this copy through `[patch.crates-io]`.
Every change is in `patches/matrix-sdk-ui.patch`, which `scripts/vendor.py` checks and
applies.

Six changes to the code, marked "Caelum patch" in the source:

- The timeline reads polls by their names in the Matrix specification
  (`m.poll.start`, `m.poll.response`, `m.poll.end`), which upstream leaves out,
  as well as by the unstable ones. It turns their content into that of the
  unstable events as they come in. `PollState::is_stable` tells which kind
  started a poll, so that it can be answered in kind.
- In the browser, the date dividers ask for the time zone once a minute rather
  than for every item on every change, which held the page up for most of a
  second in a timeline of a few thousand items.
- `SpaceService`'s filters include the joined spaces below the first two
  levels, which upstream leaves out, so that these can be opened too.
- `SyncService` stops with an error where the server says that the account is
  locked (`M_USER_LOCKED`), rather than go offline: as the server can be
  reached, it would come back at once and ask again, without end.
- `EmbeddedEvent` (a quoted message or a thread's latest) and
  `ThreadListItemEvent` keep the event's JSON, as `EventTimelineItem` does:
  their content has only the fields that ruma knows, so not that a file is
  hidden (MSC4193).
- The room list asks for `m.room.policy` (MSC4284) of the rooms that are open,
  so that their settings can show which policy server they have.

The tests in `tests/` are left out, and with them their entry in `Cargo.toml`.

Drop this patch once a matrix-sdk-ui release reads stable polls, keeps the
time zone, lists spaces at every level, stops syncing locked accounts and
gives the JSON of quoted messages and threads.
