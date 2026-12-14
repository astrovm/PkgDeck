# PkgDeck

One app for every package manager.

Search, install, update, and clean up software, from the app or the `pkd` command line.

[![Firefox details in the Modern style, dark mode](docs/screenshots/details.png)](docs/screenshots/details.png?raw=true)

[See all nine styles](#styles)

## ✨ Features

| Page          | What it does                                                                |
| ------------- | --------------------------------------------------------------------------- |
| **Search**    | Compare results across sources and install for you or the whole system      |
| **Installed** | Browse installed packages and spot duplicate installs                       |
| **Updates**   | Apply one update, a selection, or everything at once                        |
| **Clean**     | See how much space each task frees, preview it, or clean automatically      |
| **Settings**  | Turn package managers on or off, manage repositories, and set up checks     |

PkgDeck works with the package managers you already have, like APT, Flatpak, Snap, Homebrew, npm, Cargo, Docker, and Podman.

Not every feature works with every source. See [supported sources](docs/gui.md) for details.

## 📦 Install

### Linux (Flatpak, recommended)

[Install PkgDeck](https://flatpak.4st.li/apps/io.github.astrovm.PkgDeck/install/) with one click, or run:

```sh
flatpak install https://flatpak.4st.li/io.github.astrovm.PkgDeck.flatpakref
```

Open PkgDeck from your app menu, or run `flatpak run io.github.astrovm.PkgDeck`.

Updates arrive through your software manager or `flatpak update`.

[GitHub Releases](https://github.com/astrovm/PkgDeck/releases/latest) also has AppImage and Snap packages.

### macOS (Homebrew)

```sh
brew tap astrovm/pkgdeck https://github.com/astrovm/PkgDeck
brew trust astrovm/pkgdeck
brew install astrovm/pkgdeck/pkgdeck
```

- This installs PkgDeck.app in `/Applications` and the `pkd` CLI.
- It needs macOS 26 or later.
- `brew trust` lets `brew upgrade` keep PkgDeck up to date. Without it, Homebrew 6 and later skip PkgDeck when upgrading.
- On Linux, `brew install astrovm/pkgdeck/pkd` installs only the CLI.

## Styles

The [Modern preview](docs/screenshots/details.png?raw=true) uses dark mode.
Choose a style in [**Settings** → **Appearance**](docs/gui.md#appearance).
Each style supports light and dark modes.

Expand a style to preview it. Select the screenshot to open it at full size.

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

## ⌨️ Command line

With Flatpak, run the CLI like this:

```sh
flatpak run --command=pkd io.github.astrovm.PkgDeck
```

Add an alias to type `pkd` instead:

```sh
alias pkd='flatpak run --command=pkd io.github.astrovm.PkgDeck'
```

With other installs, run `pkd` directly:

```sh
pkd sources                      # list available package managers
pkd search vlc --from flatpak    # search one source
pkd list --from apt              # list installed packages
pkd refresh                      # check for updates
pkd upgrade                      # install the updates found
pkd update                       # check for updates, then install them
```

![pkd search ripgrep --from apt showing three matching packages](docs/screenshots/cli-search.png)

`pkd` shows what will change and asks before doing it. Pass `--yes` to skip the question.

System-wide changes may ask for your password.

See the [CLI guide](docs/cli.md) for all commands.

## 🛠️ Build from source

Install the [prerequisites](docs/development.md#sdk-and-prerequisites), then run:

```sh
source scripts/dev-env.sh
cargo run --locked -p pkgdeck
```

## 📚 Documentation

- [GUI guide](docs/gui.md)
- [CLI guide](docs/cli.md)
- [Development and tests](docs/development.md)
- [Packages and releases](docs/distribution.md)
- [Host access and authorization](docs/host-execution.md)
