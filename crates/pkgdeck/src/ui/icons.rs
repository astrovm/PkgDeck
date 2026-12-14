//! PkgDeck's icons, the same line drawings as the Qt app's DeckIcon.qml:
//! polylines on a 24×24 grid, stroked in one colour.

/// The strokes of the icon called `name`, as `[x0, y0, x1, y1, …]`.
pub fn strokes(name: &str) -> &'static [&'static [f32]] {
    match name {
        "package" => &[
            &[
                3.0, 7.0, 12.0, 2.0, 21.0, 7.0, 21.0, 17.0, 12.0, 22.0, 3.0, 17.0, 3.0, 7.0, 12.0,
                12.0, 21.0, 7.0,
            ],
            &[12.0, 12.0, 12.0, 22.0],
            &[7.0, 4.8, 16.0, 9.8],
        ],
        "discover" => &[
            &[4.0, 4.0, 10.0, 4.0, 10.0, 10.0, 4.0, 10.0, 4.0, 4.0],
            &[14.0, 4.0, 20.0, 4.0, 20.0, 10.0, 14.0, 10.0, 14.0, 4.0],
            &[4.0, 14.0, 10.0, 14.0, 10.0, 20.0, 4.0, 20.0, 4.0, 14.0],
            &[14.0, 14.0, 20.0, 14.0, 20.0, 20.0, 14.0, 20.0, 14.0, 14.0],
        ],
        "search" => &[&[15.0, 15.0, 21.0, 21.0]],
        "installed" => &[&[3.0, 12.0, 9.0, 18.0, 21.0, 5.0]],
        "up" => &[&[5.0, 15.0, 12.0, 8.0, 19.0, 15.0]],
        "down" => &[&[5.0, 9.0, 12.0, 16.0, 19.0, 9.0]],
        "fwupd" => &[
            &[6.0, 6.0, 18.0, 6.0, 18.0, 18.0, 6.0, 18.0, 6.0, 6.0],
            &[9.0, 9.0, 15.0, 9.0, 15.0, 15.0, 9.0, 15.0, 9.0, 9.0],
            &[3.0, 9.0, 6.0, 9.0],
            &[3.0, 15.0, 6.0, 15.0],
            &[18.0, 9.0, 21.0, 9.0],
            &[18.0, 15.0, 21.0, 15.0],
            &[9.0, 3.0, 9.0, 6.0],
            &[15.0, 3.0, 15.0, 6.0],
            &[9.0, 18.0, 9.0, 21.0],
            &[15.0, 18.0, 15.0, 21.0],
        ],
        "updates" => &[
            &[12.0, 21.0, 12.0, 3.0],
            &[5.0, 10.0, 12.0, 3.0, 19.0, 10.0],
        ],
        "sources" => &[
            &[3.0, 3.0, 21.0, 3.0, 21.0, 10.0, 3.0, 10.0, 3.0, 3.0],
            &[3.0, 14.0, 21.0, 14.0, 21.0, 21.0, 3.0, 21.0, 3.0, 14.0],
            &[7.0, 6.0, 7.0, 7.0],
            &[7.0, 17.0, 7.0, 18.0],
        ],
        "settings" => &[
            &[3.0, 6.0, 8.0, 6.0],
            &[12.0, 6.0, 21.0, 6.0],
            &[3.0, 12.0, 14.0, 12.0],
            &[18.0, 12.0, 21.0, 12.0],
            &[3.0, 18.0, 6.0, 18.0],
            &[10.0, 18.0, 21.0, 18.0],
            &[8.0, 3.0, 8.0, 9.0, 12.0, 9.0, 12.0, 3.0, 8.0, 3.0],
            &[14.0, 9.0, 14.0, 15.0, 18.0, 15.0, 18.0, 9.0, 14.0, 9.0],
            &[6.0, 15.0, 6.0, 21.0, 10.0, 21.0, 10.0, 15.0, 6.0, 15.0],
        ],
        "help" => &[
            &[
                9.0, 8.0, 9.0, 6.0, 15.0, 6.0, 16.0, 9.0, 12.0, 12.0, 12.0, 14.0,
            ],
            &[12.0, 17.0, 12.0, 18.0],
        ],
        "install" => &[
            &[12.0, 3.0, 12.0, 16.0],
            &[7.0, 11.0, 12.0, 16.0, 17.0, 11.0],
            &[4.0, 16.0, 4.0, 21.0, 20.0, 21.0, 20.0, 16.0],
        ],
        "remove" => &[
            &[4.0, 6.0, 20.0, 6.0],
            &[9.0, 6.0, 9.0, 3.0, 15.0, 3.0, 15.0, 6.0],
            &[6.0, 6.0, 7.0, 21.0, 17.0, 21.0, 18.0, 6.0],
            &[10.0, 10.0, 10.0, 17.0],
            &[14.0, 10.0, 14.0, 17.0],
        ],
        "refresh" => &[
            &[20.0, 3.0, 20.0, 9.0, 14.0, 9.0],
            &[4.0, 21.0, 4.0, 15.0, 10.0, 15.0],
        ],
        "cancel" => &[&[5.0, 5.0, 19.0, 19.0], &[19.0, 5.0, 5.0, 19.0]],
        "activity" => &[&[
            2.0, 12.0, 6.0, 12.0, 9.0, 4.0, 15.0, 20.0, 18.0, 12.0, 22.0, 12.0,
        ]],
        "bell" => &[
            &[
                6.0, 17.0, 6.0, 10.0, 7.0, 7.0, 9.0, 5.0, 12.0, 4.0, 15.0, 5.0, 17.0, 7.0, 18.0,
                10.0, 18.0, 17.0, 20.0, 19.0, 4.0, 19.0, 6.0, 17.0,
            ],
            &[10.0, 22.0, 14.0, 22.0],
        ],
        "filter" => &[&[
            3.0, 5.0, 21.0, 5.0, 14.0, 13.0, 14.0, 20.0, 10.0, 22.0, 10.0, 13.0, 3.0, 5.0,
        ]],
        "apt" => &[
            &[3.0, 4.0, 21.0, 4.0, 21.0, 9.0, 3.0, 9.0, 3.0, 4.0],
            &[5.0, 9.0, 5.0, 21.0, 19.0, 21.0, 19.0, 9.0],
            &[9.0, 13.0, 15.0, 13.0],
        ],
        "homebrew" => &[
            &[4.0, 6.0, 16.0, 6.0, 16.0, 21.0, 4.0, 21.0, 4.0, 6.0],
            &[16.0, 8.0, 21.0, 8.0, 21.0, 16.0, 16.0, 16.0],
            &[7.0, 2.0, 7.0, 3.0],
            &[12.0, 2.0, 12.0, 3.0],
        ],
        "homebrew-cask" => &[
            &[4.0, 6.0, 16.0, 6.0, 16.0, 21.0, 4.0, 21.0, 4.0, 6.0],
            &[16.0, 8.0, 21.0, 8.0, 21.0, 16.0, 16.0, 16.0],
            &[7.0, 2.0, 7.0, 3.0],
            &[12.0, 2.0, 12.0, 3.0],
        ],
        "docker" => &[
            &[3.0, 7.0, 7.0, 7.0, 7.0, 11.0, 3.0, 11.0, 3.0, 7.0],
            &[8.0, 7.0, 12.0, 7.0, 12.0, 11.0, 8.0, 11.0, 8.0, 7.0],
            &[13.0, 7.0, 17.0, 7.0, 17.0, 11.0, 13.0, 11.0, 13.0, 7.0],
            &[8.0, 2.0, 12.0, 2.0, 12.0, 6.0, 8.0, 6.0, 8.0, 2.0],
            &[13.0, 2.0, 17.0, 2.0, 17.0, 6.0, 13.0, 6.0, 13.0, 2.0],
            &[
                2.0, 12.0, 20.0, 12.0, 19.0, 17.0, 15.0, 20.0, 8.0, 20.0, 4.0, 17.0, 2.0, 12.0,
            ],
            &[20.0, 10.0, 22.0, 10.0, 22.0, 12.0, 20.0, 12.0],
        ],
        "podman" => &[
            &[
                12.0, 2.0, 18.0, 5.0, 21.0, 11.0, 19.0, 18.0, 12.0, 22.0, 5.0, 18.0, 3.0, 11.0,
                6.0, 5.0, 12.0, 2.0,
            ],
            &[
                8.0, 9.0, 10.0, 7.0, 13.0, 7.0, 16.0, 10.0, 16.0, 14.0, 13.0, 17.0, 9.0, 16.0, 7.0,
                13.0, 8.0, 9.0,
            ],
            &[11.0, 11.0, 13.0, 11.0, 13.0, 13.0, 11.0, 13.0, 11.0, 11.0],
        ],
        "cargo" => &[
            &[
                3.0, 7.0, 12.0, 2.0, 21.0, 7.0, 21.0, 17.0, 12.0, 22.0, 3.0, 17.0, 3.0, 7.0,
            ],
            &[3.0, 7.0, 12.0, 12.0, 21.0, 7.0],
            &[12.0, 12.0, 12.0, 22.0],
        ],
        "npm" => &[
            &[2.0, 7.0, 22.0, 7.0, 22.0, 17.0, 2.0, 17.0, 2.0, 7.0],
            &[7.0, 14.0, 7.0, 10.0, 11.0, 10.0, 11.0, 14.0],
            &[13.0, 14.0, 13.0, 10.0, 17.0, 10.0, 17.0, 14.0],
        ],
        "pnpm" => &[
            &[2.0, 7.0, 22.0, 7.0, 22.0, 17.0, 2.0, 17.0, 2.0, 7.0],
            &[8.0, 19.0, 8.0, 10.0, 16.0, 10.0, 16.0, 14.0, 8.0, 14.0],
        ],
        "bun" => &[&[
            8.0, 20.0, 8.0, 4.0, 15.0, 4.0, 15.0, 10.0, 8.0, 10.0, 16.0, 10.0, 16.0, 17.0, 8.0,
            17.0,
        ]],
        "pip" => &[
            &[4.0, 4.0, 20.0, 4.0, 20.0, 20.0, 4.0, 20.0, 4.0, 4.0],
            &[
                9.0, 8.0, 15.0, 8.0, 15.0, 13.0, 12.0, 16.0, 9.0, 13.0, 9.0, 8.0, 9.0, 8.0,
            ],
        ],
        "pipx" => &[
            &[4.0, 4.0, 20.0, 4.0, 20.0, 20.0, 4.0, 20.0, 4.0, 4.0],
            &[9.0, 9.0, 15.0, 15.0],
            &[15.0, 9.0, 9.0, 15.0],
        ],
        "uv" => &[&[
            6.0, 4.0, 18.0, 4.0, 18.0, 16.0, 12.0, 20.0, 6.0, 16.0, 6.0, 4.0,
        ]],
        "mise" => &[
            &[5.0, 10.0, 19.0, 10.0, 17.0, 20.0, 7.0, 20.0, 5.0, 10.0],
            &[3.0, 10.0, 21.0, 10.0],
            &[9.0, 7.0, 9.0, 4.0],
            &[15.0, 7.0, 15.0, 4.0],
        ],
        "composer" => &[
            &[12.0, 3.0, 20.0, 8.0, 12.0, 13.0, 4.0, 8.0, 12.0, 3.0],
            &[12.0, 13.0, 12.0, 21.0],
        ],
        "gem" => &[
            &[
                6.0, 8.0, 12.0, 3.0, 18.0, 8.0, 15.0, 21.0, 9.0, 21.0, 6.0, 8.0,
            ],
            &[6.0, 8.0, 18.0, 8.0],
            &[9.0, 8.0, 12.0, 13.0, 15.0, 8.0],
        ],
        // Sources without a mark of their own get a monogram instead; see
        // `monogram`.
        "flatpak" => &[
            &[12.0, 3.0, 21.0, 8.0, 12.0, 13.0, 3.0, 8.0, 12.0, 3.0],
            &[3.0, 12.0, 12.0, 17.0, 21.0, 12.0],
            &[3.0, 16.0, 12.0, 21.0, 21.0, 16.0],
        ],
        "snap" => &[&[
            13.0, 2.0, 5.0, 13.0, 11.0, 13.0, 10.0, 22.0, 19.0, 10.0, 13.0, 10.0, 13.0, 2.0,
        ]],
        "appimage" => &[
            &[
                6.0, 2.0, 14.0, 2.0, 19.0, 7.0, 19.0, 22.0, 6.0, 22.0, 6.0, 2.0,
            ],
            &[14.0, 2.0, 14.0, 7.0, 19.0, 7.0],
            &[10.0, 11.0, 15.0, 14.5, 10.0, 18.0, 10.0, 11.0],
        ],
        "macos-apps" => &[
            &[3.0, 4.0, 21.0, 4.0, 21.0, 20.0, 3.0, 20.0, 3.0, 4.0],
            &[3.0, 8.0, 21.0, 8.0],
            &[7.0, 11.0, 11.0, 11.0, 11.0, 16.0, 7.0, 16.0, 7.0, 11.0],
            &[13.0, 11.0, 17.0, 11.0, 17.0, 16.0, 13.0, 16.0, 13.0, 11.0],
        ],
        "mas" => &[
            &[5.0, 8.0, 19.0, 8.0, 20.0, 21.0, 4.0, 21.0, 5.0, 8.0],
            &[
                9.0, 11.0, 9.0, 6.0, 10.0, 4.0, 12.0, 3.0, 14.0, 4.0, 15.0, 6.0, 15.0, 11.0,
            ],
        ],
        "macos-updates" => &[
            &[5.0, 4.0, 19.0, 4.0, 19.0, 15.0, 5.0, 15.0, 5.0, 4.0],
            &[5.0, 15.0, 2.0, 19.0, 22.0, 19.0, 19.0, 15.0],
            &[12.0, 13.0, 12.0, 7.0],
            &[9.5, 9.5, 12.0, 7.0, 14.5, 9.5],
        ],
        // Arcs only; see `theme::icon`.
        "system-image" => &[],
        "rustup" => &[
            &[19.5, 12.0, 22.0, 12.0],
            &[17.3, 17.3, 19.07, 19.07],
            &[12.0, 19.5, 12.0, 22.0],
            &[6.7, 17.3, 4.93, 19.07],
            &[4.5, 12.0, 2.0, 12.0],
            &[6.7, 6.7, 4.93, 4.93],
            &[12.0, 4.5, 12.0, 2.0],
            &[17.3, 6.7, 19.07, 4.93],
        ],
        "toolbox" => &[
            &[3.0, 9.0, 21.0, 9.0, 21.0, 20.0, 3.0, 20.0, 3.0, 9.0],
            &[9.0, 9.0, 9.0, 5.0, 15.0, 5.0, 15.0, 9.0],
            &[3.0, 14.0, 21.0, 14.0],
        ],
        "distrobox" => &[
            &[3.0, 12.0, 11.0, 12.0, 11.0, 20.0, 3.0, 20.0, 3.0, 12.0],
            &[13.0, 12.0, 21.0, 12.0, 21.0, 20.0, 13.0, 20.0, 13.0, 12.0],
            &[8.0, 12.0, 8.0, 4.0, 16.0, 4.0, 16.0, 12.0],
        ],
        // A folder holding code.
        "projects" => &[
            &[
                3.0, 6.0, 9.5, 6.0, 11.5, 8.5, 21.0, 8.5, 21.0, 19.0, 3.0, 19.0, 3.0, 6.0,
            ],
            &[10.0, 11.5, 7.5, 14.0, 10.0, 16.5],
            &[14.0, 11.5, 16.5, 14.0, 14.0, 16.5],
        ],
        // Stacked layers, for downloads kept to build faster.
        "dev-caches" => &[
            &[12.0, 3.0, 21.0, 7.5, 12.0, 12.0, 3.0, 7.5, 12.0, 3.0],
            &[3.0, 12.0, 12.0, 16.5, 21.0, 12.0],
            &[3.0, 16.5, 12.0, 21.0, 21.0, 16.5],
        ],
        "duplicates" => &[
            &[8.0, 8.0, 20.0, 8.0, 20.0, 20.0, 8.0, 20.0, 8.0, 8.0],
            &[16.0, 8.0, 16.0, 4.0, 4.0, 4.0, 4.0, 16.0, 8.0, 16.0],
        ],
        "warning" => &[
            &[12.0, 2.0, 23.0, 21.0, 1.0, 21.0, 12.0, 2.0],
            &[12.0, 8.0, 12.0, 14.0],
            &[12.0, 17.0, 12.0, 18.0],
        ],
        "lock" => &[
            &[5.0, 11.0, 19.0, 11.0, 19.0, 21.0, 5.0, 21.0, 5.0, 11.0],
            &[
                8.0, 11.0, 8.0, 7.0, 9.2, 4.2, 12.0, 3.0, 14.8, 4.2, 16.0, 7.0, 16.0, 11.0,
            ],
            &[12.0, 15.0, 12.0, 17.0],
        ],
        "external" => &[
            &[14.0, 4.0, 20.0, 4.0, 20.0, 10.0],
            &[20.0, 4.0, 11.0, 13.0],
            &[18.0, 14.0, 18.0, 20.0, 4.0, 20.0, 4.0, 6.0, 10.0, 6.0],
        ],
        "right" => &[&[9.0, 5.0, 16.0, 12.0, 9.0, 19.0]],
        "back" => &[
            &[19.0, 12.0, 5.0, 12.0],
            &[11.0, 6.0, 5.0, 12.0, 11.0, 18.0],
        ],
        "add" => &[&[12.0, 5.0, 12.0, 19.0], &[5.0, 12.0, 19.0, 12.0]],
        "launch" => &[&[7.0, 4.0, 19.0, 12.0, 7.0, 20.0, 7.0, 4.0]],
        "info" => &[&[12.0, 11.0, 12.0, 17.0], &[12.0, 7.0, 12.0, 8.0]],
        "clock" => &[&[12.0, 7.0, 12.0, 12.0, 15.5, 14.0]],
        "spinner" => &[],
        _ => strokes("package"),
    }
}

/// Every icon name, for tests.
pub const NAMES: &[&str] = &[
    "heart",
    "package",
    "discover",
    "search",
    "installed",
    "up",
    "down",
    "fwupd",
    "updates",
    "sources",
    "settings",
    "help",
    "install",
    "remove",
    "refresh",
    "cancel",
    "activity",
    "bell",
    "filter",
    "apt",
    "homebrew",
    "homebrew-cask",
    "docker",
    "podman",
    "cargo",
    "npm",
    "pnpm",
    "bun",
    "pip",
    "pipx",
    "uv",
    "mise",
    "composer",
    "gem",
    "flatpak",
    "snap",
    "appimage",
    "macos-apps",
    "mas",
    "macos-updates",
    "system-image",
    "rustup",
    "toolbox",
    "distrobox",
    "projects",
    "dev-caches",
    "duplicates",
    "warning",
    "lock",
    "external",
    "right",
    "back",
    "add",
    "launch",
    "info",
    "clock",
    "spinner",
];

/// Whether `name` has a drawing of its own, rather than the package
/// fallback.
pub fn drawn(name: &str) -> bool {
    NAMES.contains(&name)
}

/// Letters that stand in for a source with no drawing of its own: short,
/// and different from every other source's.
pub fn monogram(id: &str) -> &str {
    match id {
        "dnf" => "Dn",
        "pacman" => "Pm",
        "aur" => "Au",
        "zypper" => "Zy",
        "apk" => "Ak",
        "xbps" => "Xb",
        "macports" => "Mp",
        "go" => "Go",
        "dotnet" => ".N",
        "pixi" => "Px",
        "conda" => "Cd",
        "nix" => "Nx",
        "oh-my-zsh" => "Oz",
        "codex" => "Cx",
        "claude" => "Cl",
        "grok" => "Gk",
        "opencode" => "Oc",
        "cursor" => "Cu",
        "copilot" => "Cp",
        "kiro" => "Ki",
        "antigravity" => "Ag",
        "amp" => "Am",
        "droid" => "Dr",
        "solana" => "So",
        "anchor" => "An",
        "foundry" => "Fo",
        "cua" => "Ca",
        "cua-driver" => "CD",
        "steam" => "St",
        "system-files" => "Sf",
        other => other.get(..1).unwrap_or(""),
    }
}

/// Outlines, each a list of points.
pub type Shapes = std::rc::Rc<[Vec<(f32, f32)>]>;

/// The convex shapes icon `name` closes: each stroke that comes back to
/// where it started, up to that point. Found once per icon, since every
/// frame paints them.
pub fn closed_shapes(name: &str) -> Shapes {
    thread_local! {
        static FOUND: std::cell::RefCell<std::collections::HashMap<String, Shapes>> = Default::default();
    }
    FOUND.with_borrow_mut(|found| {
        if let Some(shapes) = found.get(name) {
            return shapes.clone();
        }
        let shapes: Shapes = find_closed_shapes(name).into();
        found.insert(name.to_owned(), shapes.clone());
        shapes
    })
}

fn find_closed_shapes(name: &str) -> Vec<Vec<(f32, f32)>> {
    strokes(name)
        .iter()
        .filter_map(|line| {
            let points: Vec<(f32, f32)> = line.chunks(2).map(|xy| (xy[0], xy[1])).collect();
            let start = *points.first()?;
            let end = points.iter().skip(3).position(|&p| p == start)? + 3;
            let shape = points[..end].to_vec();
            convex(&shape).then_some(shape)
        })
        .collect()
}

/// Whether `points` turn the same way at every corner.
fn convex(points: &[(f32, f32)]) -> bool {
    let n = points.len();
    let turns: Vec<f32> = (0..n)
        .map(|i| {
            let (a, b, c) = (points[i], points[(i + 1) % n], points[(i + 2) % n]);
            (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0)
        })
        .filter(|turn| turn.abs() > 1e-3)
        .collect();
    // Turns near zero are gone, so each one left has a clear sign.
    n >= 3
        && (turns.iter().all(|t| t.is_sign_positive())
            || turns.iter().all(|t| t.is_sign_negative()))
}

/// The whole circles icon `name` draws, as centre and radius: the lens of
/// search, the faces of info and the clock.
pub fn rings(name: &str) -> &'static [(f32, f32, f32)] {
    match name {
        "search" => &[(10.0, 10.0, 7.0)],
        "info" | "help" | "clock" => &[(12.0, 12.0, 10.0)],
        "system-image" => &[(12.0, 12.0, 9.5)],
        "rustup" => &[(12.0, 12.0, 7.5)],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_convex_outlines_are_the_shapes_to_fill() {
        // The package's hexagon, stopping where it closes.
        assert_eq!(
            closed_shapes("package").to_vec(),
            [vec![
                (3.0, 7.0),
                (12.0, 2.0),
                (21.0, 7.0),
                (21.0, 17.0),
                (12.0, 22.0),
                (3.0, 17.0)
            ]]
        );
        assert_eq!(closed_shapes("discover").len(), 4);
        // Open strokes fill nothing.
        assert!(closed_shapes("cancel").is_empty());
        assert!(closed_shapes("installed").is_empty());
        // Squares turn one way; an L doesn't, nor do too few points.
        assert!(convex(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]));
        assert!(convex(&[(0.0, 0.0), (0.0, 1.0), (1.0, 1.0), (1.0, 0.0)]));
        assert!(!convex(&[
            (0.0, 0.0),
            (2.0, 0.0),
            (2.0, 1.0),
            (1.0, 1.0),
            (1.0, 2.0),
            (0.0, 2.0)
        ]));
        assert!(!convex(&[(0.0, 0.0), (1.0, 1.0)]));
        // An arrowhead's notch turns back.
        assert!(!convex(&[(0.0, 0.0), (4.0, 2.0), (0.0, 4.0), (1.0, 2.0)]));
        // A corner bent by a thousandth is still a straight side.
        assert!(convex(&[(0.0, 0.0), (1.0, 0.0), (2.0, 0.001), (1.0, -1.0)]));
        assert_eq!(rings("search"), [(10.0, 10.0, 7.0)]);
        assert_eq!(rings("system-image"), [(12.0, 12.0, 9.5)]);
        assert_eq!(rings("rustup"), [(12.0, 12.0, 7.5)]);
        assert!(rings("package").is_empty());
    }
    use std::collections::HashSet;

    #[test]
    fn every_source_has_its_own_mark() {
        let mut marks = HashSet::new();
        for id in pkgdeck_core::backends::BACKEND_IDS {
            let mark = if drawn(id) {
                format!("icon:{id}")
            } else {
                assert!(!monogram(id).is_empty(), "{id} has no mark");
                format!("letters:{}", monogram(id))
            };
            assert!(marks.insert(mark.clone()), "{id} shares {mark}");
        }
    }

    #[test]
    fn every_stroke_has_complete_points_inside_the_icon_grid() {
        for &name in NAMES {
            // The heart has its own Bézier path. The spinner and disk use arcs.
            if matches!(name, "heart" | "spinner" | "system-image") {
                continue;
            }
            assert!(!strokes(name).is_empty(), "{name}");
            for stroke in strokes(name) {
                let (points, rest) = stroke.as_chunks::<2>();
                assert!(rest.is_empty(), "{name}: incomplete point in {stroke:?}");
                assert!(
                    points.windows(2).any(|pair| pair[0] != pair[1]),
                    "{name}: empty stroke"
                );
                assert!(
                    stroke.iter().all(|v| (0.0..=24.0).contains(v)),
                    "{name}: {stroke:?}"
                );
            }
        }
    }

    #[test]
    fn macos_updates_fills_only_the_screen_and_keeps_the_arrow_inside_it() {
        assert!(drawn("macos-updates"));
        assert_eq!(
            closed_shapes("macos-updates").to_vec(),
            [vec![(5., 4.), (19., 4.), (19., 15.), (5., 15.)]]
        );
        let [_, base, stem, tip] = strokes("macos-updates") else {
            panic!("expected a laptop and an update arrow");
        };
        assert_eq!(*base, [5., 15., 2., 19., 22., 19., 19., 15.]);
        assert_eq!(*stem, [12., 13., 12., 7.]);
        assert_eq!(*tip, [9.5, 9.5, 12., 7., 14.5, 9.5]);
    }

    #[test]
    fn every_named_icon_has_a_drawing_of_its_own() {
        // The heart is filled, not stroked; see `theme::icon`.
        for name in NAMES
            .iter()
            .filter(|name| !matches!(**name, "package" | "heart"))
        {
            assert_ne!(strokes(name), strokes("package"), "{name}");
        }
    }

    #[test]
    fn unknown_names_fall_back_to_the_package() {
        assert!(!drawn("not-a-source"));
        assert_eq!(strokes("not-a-source"), strokes("package"));
        assert_eq!(monogram("zzz"), "z");
    }
}
