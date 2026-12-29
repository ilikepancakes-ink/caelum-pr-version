# matrix-sdk 0.21.0, patched for Caelum

Upstream: <https://github.com/matrix-org/matrix-rust-sdk> (`matrix-sdk`,
Apache-2.0). The workspace uses this copy through `[patch.crates-io]`.
Every change is in `patches/matrix-sdk.patch`, which `scripts/vendor.py` checks and
applies.

The changes to the code, marked "Caelum patch" in the source:

- The event cache subscribes the user to a thread (MSC4306) when a reply in it
  mentions them, not when one merely notifies. In a room that notifies of
  every message, any reply does, so a thread the user stopped following was
  followed again at the next reply.
- A poll by its name in the specification (`m.poll.start`) can be a room's
  latest event, as one by its unstable name can.
- In the browser, `Encryption::room_key_export` and `import_room_key_export`
  write and read what `export_room_keys` and `import_room_keys` do with files
  elsewhere, which upstream leaves out there.
- `Client::set_room_key_recipient_strategy` changes which devices get room keys
  while the client runs. Upstream takes that only from the client's builder.
- When an OAuth 2.0 sign-in service rejects the refresh token,
  `SessionChange::UnknownToken` says whether the homeserver keeps the device
  (`soft_logout`). Upstream always says that it doesn't, so its keys would be
  thrown away.
- `DehydratedDevices::renew` replaces the dehydrated device (MSC3814) with a
  fresh one after the client was restarted. Upstream does that every week, but
  only for as long as the client runs that opened the secret storage.
  `DehydratedDevices::cache_key` is public.
- `Client::room_to_read` gives a `Room` for one the user is not in, to read it
  where its history is world-readable.
- `Client::set_hidden_senders` says whose messages the app does not show in a
  room. They do not count as unread there or in its threads, and are not its
  latest event. `EventCache::hidden_senders_changed` has a room look again.
- A timeline around an event (`TimelineFocus::Event`) can go on forwards after
  it reached the newest, and then finds what came meanwhile. Upstream gives up
  there for good.
- Sliding sync asks for message retention (MSC1763) as `m.room.retention` too,
  the only name Synapse has for it. Upstream only asks for
  `org.matrix.msc1763.retention`, so it misses what a room set long ago.
- `Room::leave_with_reason` and `Room::invite_user_by_id_with_reason` say why
  the user leaves or invites someone.

The integration tests are left out, and with them their entry in `Cargo.toml`.

Drop this patch once a matrix-sdk release does all of it.
