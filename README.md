# PkgDeck

Search, install, update and clean up software on Linux and macOS.
Use your existing package managers from one app or the `pkd` command line.

[Install](#install) · [Styles](#styles) · [App guide](docs/gui.md) · [CLI reference](docs/cli.md)

[![Firefox details in the Modern style, dark mode](docs/screenshots/details.png)](docs/screenshots/details.png?raw=true)

## Install

### Linux

[Install with Flatpak](https://flatpak.4st.li/apps/io.github.astrovm.PkgDeck/install/)
or run this command.

```sh
flatpak install https://flatpak.4st.li/io.github.astrovm.PkgDeck.flatpakref
```

Open PkgDeck from your app menu. Update it with `flatpak update`.
[AppImage and Snap](https://github.com/astrovm/PkgDeck/releases/latest) are also available.

### macOS 26 or later

```sh
brew tap astrovm/pkgdeck https://github.com/astrovm/PkgDeck
brew trust astrovm/pkgdeck
brew install astrovm/pkgdeck/pkgdeck
```

Homebrew installs the app and `pkd`. Trusting the tap lets `brew upgrade` update both.

## Styles

Choose a light or dark style in [**Settings** → **Appearance**](docs/gui.md#appearance).
The first screenshot shows [Modern](docs/screenshots/details.png?raw=true).
Expand another style below. Click any image for full size.

<details>
<summary>Windows 98 · Light</summary>

[![Firefox details in the Windows 98 style, light mode](docs/screenshots/details-windows-98.png)](docs/screenshots/details-windows-98.png?raw=true)

</details>

<details>
<summary>Windows XP · Light</summary>

[![Firefox details in the Windows XP style, light mode](docs/screenshots/details-windows-xp.png)](docs/screenshots/details-windows-xp.png?raw=true)

</details>

<details>
<summary>Windows 7 · Dark</summary>

[![Firefox details in the Windows 7 style, dark mode](docs/screenshots/details-windows-7.png)](docs/screenshots/details-windows-7.png?raw=true)

</details>

<details>
<summary>Windows 11 · Dark</summary>

[![Firefox details in the Windows 11 style, dark mode](docs/screenshots/details-windows-11.png)](docs/screenshots/details-windows-11.png?raw=true)

</details>

<details>
<summary>Mac OS X Tiger · Dark</summary>

[![Firefox details in the Mac OS X Tiger style, dark mode](docs/screenshots/details-mac-os-x-tiger.png)](docs/screenshots/details-mac-os-x-tiger.png?raw=true)

</details>

<details>
<summary>macOS 27 · Light</summary>

[![Firefox details in the macOS 27 style, light mode](docs/screenshots/details-macos-27.png)](docs/screenshots/details-macos-27.png?raw=true)

</details>

<details>
<summary>KDE Plasma 6 · Dark</summary>

[![Firefox details in the KDE Plasma 6 style, dark mode](docs/screenshots/details-kde-plasma-6.png)](docs/screenshots/details-kde-plasma-6.png?raw=true)

</details>

<details>
<summary>GNOME 51 · Light</summary>

[![Firefox details in the GNOME 51 style, light mode](docs/screenshots/details-gnome-51.png)](docs/screenshots/details-gnome-51.png?raw=true)

</details>

## Command line

For Flatpak, set `alias pkd='flatpak run --command=pkd io.github.astrovm.PkgDeck'` first.

```sh
pkd sources
pkd search ripgrep --from apt
pkd list
pkd refresh
```

![pkd search ripgrep --from apt showing three matching packages](docs/screenshots/cli-search.png)

Run `pkd upgrade` to apply updates or `pkd update` to refresh first.
Review changes before confirming. System changes may require a password.

## Contributing

[Build and test](docs/development.md) · [Package engine](docs/shared-engine.md) ·
[Host permissions](docs/host-execution.md) · [Releases](docs/distribution.md)
