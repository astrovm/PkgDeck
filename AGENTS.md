# PkgDeck

Even the Flatpak can change host packages through the session bus. Use synthetic managers and private test homes. Keep the host's package database, credentials and D-Bus sockets out of tests. For changes to package execution, check [host access](docs/host-execution.md) and [plan revalidation](docs/shared-engine.md).

For launch, search, install, update or error handling, follow [verify-pkgdeck](.agents/skills/verify-pkgdeck/SKILL.md). A plain `cargo test` covers only the default workspace members, so a green run can miss the entire window.
