# AccessKit Unix 0.22.1

GPUI 0.3 requires the 0.22 series. This is the published
[accesskit_unix 0.22.1](https://crates.io/api/v1/crates/accesskit_unix/0.22.1/download)
manifest, README and source. The archive SHA-256 is
`03e156ed3802e35eefe894ef2671bc6c889303d8a7e110b5e1b48f504b91362f`.
The license files come from the [corresponding source revision](https://github.com/AccessKit/accesskit/tree/c88605b96d04431f9c3c792464a0f2f253480e94).
The MIT license includes the copyright notices from the source files.

The only code change is the [upstream cache signal fix](https://github.com/AccessKit/accesskit/commit/bffadacde348b0b73d3d7201bfb0b7f69a54b0bf)
in `src/atspi/bus.rs`. D-Bus expects one structure for each cache notification.
Passing its fields as separate arguments makes assistive tools reject the
notification. Both `AddAccessible` and `RemoveAccessible` use the same helper.

When GPUI accepts a release with the fix, remove the Cargo patch and this
directory, update the lockfile and the Linux license staging paths, then run
`scripts/tests/atspi-cache.sh target/debug/pkgdeck` with a fresh Linux build.
