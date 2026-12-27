# zbus 5.19.0, patched for Caelum

Upstream: <https://github.com/z-galaxy/zbus> (`zbus`, MIT). The workspace uses
this copy through `[patch.crates-io]`. Every change is in `patches/zbus.patch`,
which `scripts/vendor.py` checks and applies.

The patch fixes [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724)
in zbus 5: a message whose header had a field or a flag that zbus does not
know ended the connection to D-Bus. Both are now ignored, as the D-Bus
specification asks. Upstream only fixed this in 6.9.0
(<https://github.com/z-galaxy/zbus/pull/2251>), and GPUI's Linux platform needs
zbus 5 through accesskit_unix 0.22 and ashpd 0.13.

Unlike upstream, the value of an unknown field is still decoded before it is
dropped, so one that is malformed, or that names a file descriptor the message
did not bring, still ends the connection.

The changes touch `message/{field_code,fields,header,mod}.rs`, and `Cargo.toml`,
which no longer lists the tests, examples and benchmarks left out here.

cargo-deny does not check crates in `patches/` against the advisories, so look
out for new ones on zbus 5. Drop this patch once nothing needs zbus 5:
`cargo tree --target all -i zbus@5.19.0` shows what does.
