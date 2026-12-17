use super::*;
use pkgdeck_core::package::{PackageId, Scope, UpdateAvailability};
use std::io::Write;

/// Waits for a background thread, yielding before each check.
/// Its retry test covers waiting even when real loads finish immediately.
/// A load that never finishes fails the test after a minute, so a
/// mutated catalog cannot keep a mutation run busy until its timeout.
fn settle(done: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        std::thread::yield_now();
        if done() {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the background load never finished"
        );
    }
}

#[test]
fn shared_metadata_api_warms_enriches_and_invalidates_the_catalog() {
    const CHILD: &str = "PKGDECK_METADATA_API_FIXTURE";
    if std::env::var_os(CHILD).is_none() {
        // Other controller tests use the same process-wide cache. Keep
        // this test's invalidation and catalog fixture in a fresh child.
        let result = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "metadata::tests::shared_metadata_api_warms_enriches_and_invalidates_the_catalog",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .expect("start isolated metadata test");
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let sources = Sources {
        catalog: || {
            let mut catalog = Catalog::default();
            catalog.xml(APP);
            catalog
        },
        fetch: |url, _| {
            assert_eq!(url, "https://flathub.org/api/v2/appstream/org.example.New");
            r#"{"id":"org.example.New","name":"Remote-only app","screenshots":[]}"#.into()
        },
    };
    let mut player = package("flatpak", "org.example.Player");
    player.id.remote = Some("flathub".into());
    assert!(cached_info(&player).is_none());
    assert!(will_fetch(&player));
    warm(sources);
    settle(|| cached_info(&player).is_some());
    assert!(
        !will_fetch(&player),
        "the local catalog includes screenshots"
    );
    enrich_cached(&mut player);
    assert_eq!(player.display_name, "Example Player");

    let mut new = package("flatpak", "org.example.New");
    new.id.remote = Some("flathub".into());
    assert!(will_fetch(&new));
    details(&mut new, &Cancellation::default(), sources);
    assert_eq!(new.display_name, "Remote-only app");
    assert!(!will_fetch(&new), "the provider already answered");

    invalidate();
    assert!(cached_info(&player).is_none());
    assert!(cached_info(&new).is_none());
    assert!(will_fetch(&new));
    let mut native = package("apt", "player-bin");
    enrich(&mut native, sources);
    assert_eq!(native.display_name, "Example Player");
    assert!(!will_fetch(&native));
}

#[test]
fn the_app_reads_the_running_systems_catalog() {
    let host = pkgdeck_core::host::Host::current();
    let home = host.var("HOME").map(PathBuf::from);
    let expected = Catalog::load(Path::new("/"), home.as_deref(), Some(&host));
    let loaded = (SYSTEM.catalog)();
    assert_eq!(loaded.metadata_dir, expected.metadata_dir);
    assert!(loaded.apps.keys().eq(expected.apps.keys()));
    assert!(loaded.aliases.eq(&expected.aliases));
}
#[test]
fn appstream_icons_resolve_cached_remote_and_missing_assets() {
    let dir = std::env::temp_dir().join(format!("pkgdeck-catalog-icons-{}", std::process::id()));
    fs::create_dir_all(dir.join("icons/128x128")).unwrap();
    let icon = dir.join("icons/128x128/player.png");
    fs::write(&icon, "synthetic icon").unwrap();
    let mut catalog = Catalog {
        metadata_dir: Some(dir.clone()),
        ..Catalog::default()
    };
    catalog.xml(r#"<component type="desktop-application"><id>org.example.Player</id><name>Player</name><icon type="cached">player.png</icon></component>"#);
    let mut app = package("flatpak", "org.example.Player");
    catalog.enrich(&mut app);
    assert_eq!(app.icon.as_ref(), Some(&icon));
    fs::write(dir.join("icons/decoy.png"), "not in an icon size folder")
        .expect("write a decoy outside the icon folder");
    assert!(catalog.resolve_icon("../decoy.png", "cached").is_none());
    assert!(catalog.resolve_icon("../player.png", "cached").is_none());
    assert!(catalog.resolve_icon("missing.png", "cached").is_none());
    assert!(catalog
        .resolve_icon("http://example.invalid/icon.png", "remote")
        .is_none());
    assert_eq!(
        catalog.resolve_icon("https://example.invalid/icon.png", "remote"),
        Some(PathBuf::from("https://example.invalid/icon.png"))
    );
    // DEP-11 prefers a stock icon and falls back to the first cached
    // entry that names a file present in the metadata directory.
    let stock = dir.join("stock.png");
    fs::write(&stock, "synthetic stock icon").unwrap();
    catalog.yaml(&format!(
        r#"---
Type: desktop-application
ID: org.example.Stock
Name: {{C: Stock}}
Icon: {{stock: '{}', cached: [{{name: player.png}}]}}
---
Type: desktop-application
ID: org.example.Cached
Name: {{C: Cached}}
Icon: {{stock: '{}', cached: [{{width: 64}}, {{name: missing.png}}, {{name: player.png}}]}}
---
Type: desktop-application
ID: org.example.Bare
Name: {{C: Bare}}
Icon: {{stock: '{}', cached: [{{name: missing.png}}]}}
"#,
        stock.display(),
        dir.join("absent.png").display(),
        dir.join("absent.png").display(),
    ));
    let icon_of = |name: &str| {
        catalog
            .find(&package("flatpak", name))
            .unwrap()
            .icon
            .clone()
    };
    assert_eq!(icon_of("org.example.Stock"), Some(stock));
    assert_eq!(icon_of("org.example.Cached"), Some(icon));
    assert_eq!(icon_of("org.example.Bare"), None);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn metadata_prefers_the_plain_document_only_if_both_copies_exist() {
    let root = pkgdeck_tools::Temp::new();
    for file in [
        "dual.xml",
        "dual.xml.gz",
        "solo.yaml.gz",
        "plain.yml",
        "plain",
        "ignore.gz",
    ] {
        fs::write(root.0.join(file), "fixture document").expect("write the fixture catalog");
    }
    let mut paths = BTreeSet::new();
    collect_files(&root.0, &mut paths);
    let actual = paths
        .iter()
        .filter_map(|path| path.file_name())
        .collect::<Vec<_>>();
    assert_eq!(actual, ["dual.xml", "plain.yml", "solo.yaml.gz"]);
}

const APP: &str = r#"<component type="desktop-application">
      <id>org.example.Player</id><launchable type="desktop-id">player.desktop</launchable>
      <pkgname>player-bin</pkgname><name xml:lang="es">Reproductor</name><name>Example Player</name>
      <description><p>A <em>friendly</em> player.</p><p xml:lang="es">Traducción</p><p>Second paragraph.</p></description>
      <url type="homepage">https://example.invalid/player</url>
      <developer_name>Example Studio</developer_name><project_license>MIT</project_license>
      <screenshots>
        <screenshot><caption>Library</caption><image type="thumbnail">https://example.invalid/thumb.png</image><image type="source">https://example.invalid/player.png</image></screenshot>
        <screenshot><image>https://example.invalid/player.png</image></screenshot>
        <screenshot><image>file:///etc/passwd</image></screenshot>
      </screenshots>
    </component>"#;
fn package(backend: &str, name: &str) -> Package {
    Package {
        id: PackageId {
            backend: backend.into(),
            name: name.into(),
            architecture: "test".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        },
        display_name: name.into(),
        summary: String::new(),
        installed_version: None,
        candidate_version: Some("1".into()),
        update: UpdateAvailability::Unknown,
        icon: None,
        component_ids: vec![],
        homepages: vec![],
        adopt_with: None,
        waiting_until: None,
    }
}
#[test]
fn desktop_names_keep_native_identities_and_ignore_unrelated_packages() {
    let mut catalog = Catalog::default();
    catalog.xml(APP);
    for (backend, name) in [
        ("apt", "player-bin"),
        ("flatpak", "org.example.Player"),
        ("snap", "player"),
    ] {
        let mut p = package(backend, name);
        let identity = p.id.clone();
        catalog.enrich(&mut p);
        assert_eq!(p.display_name, "Example Player");
        assert_eq!(p.id, identity);
        let info = catalog.find(&p).unwrap();
        assert_eq!(info.description, "A friendly player.\n\nSecond paragraph.");
        assert_eq!(
            info.homepage.as_deref(),
            Some("https://example.invalid/player")
        );
        assert_eq!(
            info.screenshots,
            [Screenshot {
                url: "https://example.invalid/player.png".into(),
                caption: "Library".into()
            }]
        );
    }
    for (backend, name) in [
        ("npm", "player"),
        ("apt", "libplayer"),
        ("flatpak", "player-bin"),
    ] {
        let mut p = package(backend, name);
        catalog.enrich(&mut p);
        assert_eq!(p.display_name, name);
        assert!(catalog.find(&p).is_none());
    }
    let mut p = package("dnf", "different-native-name");
    p.component_ids.push("org.example.Player.desktop".into());
    catalog.enrich(&mut p);
    assert_eq!(p.display_name, "Example Player");
}

#[test]
fn appstream_uses_only_desktop_aliases_the_homepage_and_real_list_items() {
    let mut catalog = Catalog::default();
    catalog.xml(
        r#"<components><component type="desktop-application">
            <id>org.example.Editor</id><name>Editor</name>
            <launchable type="service">org.example.Editor.Service</launchable>
            <launchable type="desktop-id">org.example.Editor.Alias.desktop</launchable>
            <url type="help">https://example.invalid/help</url>
            <url type="homepage">https://example.invalid/editor</url>
            <description><p>Write<br/>notes</p><ol>
                <li>Start a note</li><p>Not a list item</p><li>Save it</li>
            </ol></description>
        </component></components>"#,
    );
    assert!(catalog
        .find(&package("flatpak", "org.example.Editor.Service"))
        .is_none());
    let alias = package("flatpak", "org.example.Editor.Alias");
    let info = catalog
        .find(&alias)
        .expect("desktop ID identifies the application");
    assert_eq!(
        info.homepage.as_deref(),
        Some("https://example.invalid/editor")
    );
    assert_eq!(
        info.description,
        "Write notes\n\n1. Start a note\n2. Save it"
    );
}

#[test]
fn optional_xml_metadata_is_resilient_and_screenshots_are_bounded() {
    let mut catalog = Catalog::default();
    catalog.xml("not xml");
    catalog.xml(r#"<components><component type="addon"><id>addon</id></component><component type="runtime"><id>runtime</id></component><component type="desktop-application"><name>No ID</name></component></components>"#);
    assert!(catalog.apps.is_empty());
    // Legacy "desktop" and console apps are applications too.
    catalog.xml(r#"<components><component type="desktop"><id>org.example.Legacy</id><name>Legacy Browser</name></component><component type="console-application"><id>org.example.Tool</id><name>Terminal Tool</name></component></components>"#);
    assert_eq!(
        catalog
            .find(&package("flatpak", "org.example.Legacy"))
            .unwrap()
            .name,
        "Legacy Browser"
    );
    assert_eq!(
        catalog
            .find(&package("flatpak", "org.example.Tool"))
            .unwrap()
            .name,
        "Terminal Tool"
    );
    catalog.apps.clear();
    catalog.aliases.clear();
    catalog.xml(APP);
    catalog.xml(r#"<component type="desktop-application"><id>org.example.Player</id><name xml:lang="en">Updated name</name></component>"#);
    let info = catalog
        .find(&package("flatpak", "org.example.Player"))
        .unwrap();
    assert_eq!(info.name, "Updated name");
    assert!(!info.description.is_empty());
    assert!(info.homepage.is_some());
    assert_eq!(info.publisher.as_deref(), Some("Example Studio"));
    assert_eq!(info.license.as_deref(), Some("MIT"));
    assert_eq!(info.screenshots.len(), 1);
    let shots: String = (0..12)
        .map(|n| format!("<screenshot><image>https://example.invalid/{n}.png</image></screenshot>"))
        .collect();
    catalog.xml(&format!(r#"<component type="desktop-application"><id>many</id><screenshots>{shots}</screenshots></component>"#));
    let info = catalog.find(&package("apt", "many")).unwrap();
    assert_eq!(info.screenshots.len(), 8);
    let mut p = package("apt", "many");
    catalog.enrich(&mut p);
    assert_eq!(p.display_name, "many");
}
#[test]
fn dep11_names_descriptions_and_images_use_default_or_english_metadata() {
    let mut catalog = Catalog::default();
    catalog.yaml(
        r#"---
File: DEP-11
---
Type: addon
ID: ignored
---
Type: desktop-application
Name: missing id
---
Type: desktop-application
ID: org.example.Editor.desktop
Launchable: {desktop-id: [editor-app.desktop]}
Package: editor
Name: {C: Example Editor, es: Editor de ejemplo}
Description: {en: '<p>Edit <em>text</em>.</p>'}
DeveloperName: {C: Example Editors}
ProjectLicense: GPL-3.0-only
Url: {homepage: 'https://example.invalid/editor'}
Screenshots:
  - source-image: {url: 'https://example.invalid/editor.png'}
    caption: {en: Editing}
  - source-image: {url: 'http://example.invalid/insecure.png'}
  - caption: No image
---
Type: desktop-application
ID: plain
Name: Plain Name
Description: '&invalid;'
---
[broken
"#,
    );
    let info = catalog.find(&package("apt", "editor")).unwrap();
    assert_eq!(info.name, "Example Editor");
    assert_eq!(
        catalog.find(&package("apt", "editor-app")).unwrap().name,
        "Example Editor"
    );
    assert_eq!(info.description, "Edit text.");
    assert_eq!(info.publisher.as_deref(), Some("Example Editors"));
    assert_eq!(info.license.as_deref(), Some("GPL-3.0-only"));
    assert_eq!(
        info.homepage.as_deref(),
        Some("https://example.invalid/editor")
    );
    assert_eq!(
        info.screenshots,
        [Screenshot {
            url: "https://example.invalid/editor.png".into(),
            caption: "Editing".into()
        }]
    );
    let info = catalog.find(&package("flatpak", "plain")).unwrap();
    assert_eq!(info.name, "Plain Name");
    assert!(info.description.is_empty());
    assert!(info.screenshots.is_empty());
}
#[test]
fn discovers_local_system_user_and_compressed_catalogs_without_network() {
    let temp = pkgdeck_tools::Temp::new();
    let home = temp.0.join("home/test");
    let system = temp.0.join("usr/share/metainfo");
    let remote = home.join(".local/share/flatpak/appstream/example/test/active");
    let dep11 = temp.0.join("var/lib/apt/lists");
    for dir in [&system, &remote, &dep11] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(system.join("player.xml"), APP).unwrap();
    // An uncompressed catalog takes precedence over its compressed copy.
    fs::write(system.join("player.xml.gz"), b"broken gzip").unwrap();
    fs::write(system.join("ignored.txt"), APP).unwrap();
    fs::write(system.join("bad.xml"), [0xff]).unwrap();
    fs::write(system.join("bad.xml.gz"), b"broken gzip").unwrap();
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gzip.write_all(
        APP.replace("org.example.Player", "org.example.Remote")
            .as_bytes(),
    )
    .unwrap();
    fs::write(remote.join("appstream.xml.gz"), gzip.finish().unwrap()).unwrap();
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gzip.write_all(
        b"Type: desktop-application\nID: org.example.Dep\nPackage: dep\nName: Dependency Browser\n",
    )
    .unwrap();
    fs::write(dep11.join("example.yml.gz"), gzip.finish().unwrap()).unwrap();
    let catalog = Catalog::load(&temp.0, Some(&home), None);
    assert_eq!(
        catalog.find(&package("apt", "player-bin")).unwrap().name,
        "Example Player"
    );
    assert!(catalog
        .find(&package("flatpak", "org.example.Remote"))
        .is_some());
    assert_eq!(
        catalog.find(&package("apt", "dep")).unwrap().name,
        "Dependency Browser"
    );
    assert!(Catalog::load(&temp.0.join("absent"), None, None)
        .apps
        .is_empty());
}

#[test]
fn catalog_reader_accepts_its_size_limit_but_rejects_one_extra_byte() {
    let temp = pkgdeck_tools::Temp::new();
    let path = temp.0.join("sparse.xml");
    let file = fs::File::create(&path).expect("open a local catalog fixture");
    // Sparse bytes let the test exercise the reader limit without making
    // a large generated fixture or running a decompressor.
    let limit = 64 * 1024 * 1024;
    file.set_len(limit).expect("set catalog size at the limit");
    assert_eq!(
        read_catalog(&path).map(|text| text.len() as u64),
        Some(limit)
    );
    file.set_len(limit + 1).expect("exceed the catalog limit");
    assert!(read_catalog(&path).is_none());
}
#[test]
fn catalog_media_base_resolves_relative_screenshot_paths() {
    let mut catalog = Catalog::default();
    catalog.xml(r#"<components media_baseurl="https://example.invalid/media/"><component type="desktop-application"><id>relative</id><screenshots><screenshot><image>app/image.png</image></screenshot></screenshots></component></components>"#);
    assert_eq!(
        catalog
            .find(&package("flatpak", "relative"))
            .unwrap()
            .screenshots[0]
            .url,
        "https://example.invalid/media/app/image.png"
    );
    catalog.yaml("File: DEP-11\nMediaBaseUrl: https://example.invalid/media\n---\nType: desktop-application\nID: relative-yaml\nScreenshots:\n  - source-image: {url: 'app/yaml.png'}\n");
    assert_eq!(
        catalog
            .find(&package("flatpak", "relative-yaml"))
            .unwrap()
            .screenshots[0]
            .url,
        "https://example.invalid/media/app/yaml.png"
    );
    for (path, base) in [
        ("relative.png", None),
        ("", Some("https://example.invalid")),
        ("//elsewhere/image", Some("https://example.invalid")),
        ("relative.png", Some("file:///tmp")),
    ] {
        assert!(image_url(path, base).is_none());
    }
}
#[test]
fn refreshed_catalog_replaces_old_metadata_without_publishing_stale_loads() {
    let cache = CatalogCache::default();
    let first = cache.get(|| {
        let mut c = Catalog::default();
        c.xml(APP);
        c
    });
    assert_eq!(
        first.find(&package("apt", "player-bin")).unwrap().name,
        "Example Player"
    );
    cache.get(|| panic!("unchanged catalog must be reused"));
    cache.invalidate();
    assert!(cache.cached().is_none());
    let second = cache.get(|| {
        let mut c = Catalog::default();
        c.xml(&APP.replace("Example Player", "New Player"));
        c
    });
    assert_eq!(
        second.find(&package("apt", "player-bin")).unwrap().name,
        "New Player"
    );
    assert!(!Arc::ptr_eq(&first, &second));
    cache.invalidate();
    cache.get(|| {
        cache.invalidate();
        Catalog::default()
    });
    assert!(
        cache.cached().is_none(),
        "a refresh during parsing must not publish the superseded catalog"
    );
}
#[test]
fn desktop_fallback_matches_exact_sources_and_appstream_enriches_all_aliases() {
    let temp = pkgdeck_tools::Temp::new();
    let dir = temp.0.join("var/lib/snapd/desktop/applications");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("player.desktop"), "[Desktop Entry]\nType=Application\nName=Desktop Player\nComment=Local description\nX-SnapInstanceName=player-snap\nX-Flatpak=org.example.Player\n[Desktop Action Other]\nName=Wrong action name\n").unwrap();
    for (name, text) in [
        ("hidden", "Type=Application\nHidden=true\nName=Hidden"),
        ("helper", "Type=Application\nNoDisplay=true\nName=Helper"),
        ("link", "Type=Link\nName=Link"),
        ("unnamed", "Type=Application"),
    ] {
        fs::write(
            dir.join(format!("{name}.desktop")),
            format!("[Desktop Entry]\n{text}"),
        )
        .unwrap();
    }
    let mut catalog = Catalog::load(&temp.0, None, None);
    assert_eq!(
        catalog.find(&package("snap", "player-snap")).unwrap().name,
        "Desktop Player"
    );
    assert!(catalog.find(&package("apt", "player-snap")).is_none());
    assert!(catalog.find(&package("apt", "hidden")).is_none());
    catalog.xml(APP);
    let info = catalog.find(&package("snap", "player-snap")).unwrap();
    assert_eq!(info.name, "Example Player");
    assert_eq!(
        info.screenshots.len(),
        1,
        "aliases must resolve the richer AppStream record"
    );
    catalog.desktop(&temp.0.join("absent.desktop"));
}

#[test]
fn desktop_fallback_keeps_fields_across_long_comments_and_malformed_lines() {
    let temp = pkgdeck_tools::Temp::new();
    let icon = temp.0.join("player.png");
    fs::write(&icon, b"fixture icon").expect("write the icon fixture");
    let desktop = temp.0.join("org.example.Player.desktop");
    fs::write(
        &desktop,
        format!(
            "#{}\n[Desktop Entry]\nType=Application\nName=Player\n\nName\n\
             Icon={}\nComment=Plays local music\n",
            " ".repeat(4096),
            icon.display()
        ),
    )
    .expect("write the desktop-entry fixture");
    let mut catalog = Catalog::default();
    catalog.desktop(&desktop);
    let application = package("flatpak", "org.example.Player");
    let metadata = catalog.find(&application).expect("desktop metadata");
    assert_eq!(metadata.name, "Player");
    assert_eq!(metadata.description, "Plays local music");
    assert_eq!(metadata.icon.as_ref(), Some(&icon));
}
#[test]
fn remote_providers_are_source_scoped_and_reject_foreign_identities() {
    let mut flatpak = package("flatpak", "org.example.Player");
    assert!(provider_url(&flatpak).is_none());
    flatpak.id.remote = Some("private".into());
    assert!(provider_url(&flatpak).is_none());
    flatpak.id.remote = Some("flathub".into());
    assert_eq!(
        provider_url(&flatpak).as_deref(),
        Some("https://flathub.org/api/v2/appstream/org.example.Player")
    );
    let json = r#"{"id":"org.example.Player","name":"Remote Player","summary":"Fallback","description":"<p>Play <em>media</em>.</p>","developer_name":"Example Studio","project_license":"MIT","urls":{"homepage":"https://example.invalid"},"screenshots":[{"caption":"Library","sizes":[{"width":320,"src":"https://example.invalid/small.webp"},{"width":1280,"src":"https://example.invalid/large.webp"}]},{"sizes":[{"src":"file:///tmp/private"}]}]}"#;
    let info = provider_info(&flatpak, json).unwrap();
    assert_eq!(info.name, "Remote Player");
    assert_eq!(info.description, "Play media.");
    assert_eq!(info.publisher.as_deref(), Some("Example Studio"));
    assert_eq!(info.license.as_deref(), Some("MIT"));
    assert_eq!(
        info.screenshots[0].url,
        "https://example.invalid/large.webp"
    );
    assert_eq!(info.screenshots.len(), 1);
    assert!(provider_info(&package("flatpak", "foreign"), json).is_none());
    assert!(provider_info(&flatpak, "broken").is_none());
    let snap = package("snap", "player");
    assert_eq!(
        provider_url(&snap).as_deref(),
        Some("https://api.snapcraft.io/v2/snaps/info/player")
    );
    let info = provider_info(&snap, r#"{"snap":{"name":"player","title":"Snap Player","summary":"Summary","store-url":"https://example.invalid/store","publisher":{"display-name":"Example Publisher"},"license":"Apache-2.0","media":[{"type":"icon","url":"https://example.invalid/icon"},{"type":"screenshot","url":"https://example.invalid/snap.png"}]}}"#).unwrap();
    assert_eq!(info.name, "Snap Player");
    assert_eq!(info.description, "Summary");
    assert_eq!(info.publisher.as_deref(), Some("Example Publisher"));
    assert_eq!(info.license.as_deref(), Some("Apache-2.0"));
    assert_eq!(info.screenshots.len(), 1);
    assert!(provider_info(&package("snap", "other"), r#"{"snap":{"name":"player"}}"#).is_none());
    for p in [
        package("snap", "../private"),
        package("snap", ""),
        package("npm", "player"),
        package("apt", "player"),
    ] {
        assert!(provider_url(&p).is_none());
    }
    assert_eq!(description("Rock & roll"), "Rock & roll");
    // Paragraphs stay apart and list items get a line each; other
    // languages, empty items and empty lists are left out.
    assert_eq!(
        description(concat!(
            "<p>Mods  made\n easy.</p><p xml:lang=\"de\">Einfach.</p>",
            "<ul><li>Finds <em>Steam</em> installs</li><li xml:lang=\"es\">Encuentra</li><li> </li><li>30 mods</li></ul>",
            "<ul><li/></ul><ol><li>Pick</li><li>Play</li></ol>",
            "Loose <b>text</b><p></p>"
        )),
        "Mods made easy.\n\n• Finds Steam installs\n• 30 mods\n\n1. Pick\n2. Play\n\nLoose text"
    );
    // A translated phrase inside an English paragraph is left out too.
    assert_eq!(
        description("<p>Hello <span xml:lang=\"de\">Hallo</span>world</p>"),
        "Hello world"
    );
    assert!(description("<broken>").is_empty());
    // A paragraph or a break inside a list item still parts the words.
    assert_eq!(
        description("<ul><li>One<p>two</p></li><li>three<br/>four</li></ul>"),
        "• One two\n• three four"
    );
}
#[test]
fn detail_fallback_keeps_local_data_and_cancellation_stops_optional_requests() {
    let snap = package("snap", "player");
    let cancel = Cancellation::default();
    let local = AppInfo {
        name: "Local Player".into(),
        description: "Local description".into(),
        ..AppInfo::default()
    };
    let info = detail_info(&snap, local.clone(), &cancel, |_| r#"{"snap":{"name":"player","title":"Remote Player","media":[{"type":"screenshot","url":"https://example.invalid/player.png"}]}}"#.into()).unwrap();
    assert_eq!(info.name, "Local Player");
    assert_eq!(info.screenshots.len(), 1);
    // A provider that can't be reached; it counts each request.
    let requests = std::cell::Cell::new(0);
    let offline = |_: &str| -> String {
        requests.set(requests.get() + 1);
        "HTTP failure".into()
    };
    // Screenshots are already there: no request.
    detail_info(&snap, info, &cancel, offline);
    assert_eq!(requests.get(), 0);
    let fallback = detail_info(&snap, local.clone(), &cancel, offline).unwrap();
    assert_eq!(fallback.description, local.description);
    assert_eq!(requests.get(), 1);
    let unsupported = package("apt", "player");
    detail_info(&unsupported, local.clone(), &cancel, offline);
    assert!(detail_info(&snap, local.clone(), &cancel, |_| {
        cancel.cancel();
        String::new()
    })
    .is_none());
    assert!(detail_info(&snap, local, &cancel, offline).is_none());
    assert_eq!(requests.get(), 1);
}
#[test]
fn warming_loads_the_catalog_once_in_the_background() {
    static LOADS: AtomicU64 = AtomicU64::new(0);
    static RELEASE: Mutex<()> = Mutex::new(());
    fn load() -> Catalog {
        LOADS.fetch_add(1, Ordering::SeqCst);
        let _released = RELEASE.lock().unwrap();
        let mut catalog = Catalog::default();
        catalog.xml(APP);
        catalog
    }
    static FIXTURE: Store = Store::new();
    let store = &FIXTURE;
    let held = RELEASE.lock().unwrap();
    store.warm(load);
    // A second call while the first load runs starts no other.
    store.warm(load);
    settle(|| LOADS.load(Ordering::SeqCst) > 0);
    drop(held);
    settle(|| store.catalog.cached().is_some() && !store.warming.load(Ordering::SeqCst));
    let mut row = package("apt", "player-bin");
    store.enrich_cached(&mut row);
    assert_eq!(row.display_name, "Example Player");
    // Loaded: nothing to do. After a change it loads again.
    store.warm(load);
    assert_eq!(LOADS.load(Ordering::SeqCst), 1);
    store.invalidate();
    store.warm(load);
    settle(|| store.catalog.cached().is_some() && !store.warming.load(Ordering::SeqCst));
    assert_eq!(LOADS.load(Ordering::SeqCst), 2);
    store.invalidate();
}
#[test]
fn opened_details_cache_provider_data_until_metadata_changes() {
    let store = Store::new();
    let cancel = Cancellation::default();
    let requests = std::cell::Cell::new(0);
    let reply = |url: &str| {
        assert_eq!(url, "https://api.snapcraft.io/v2/snaps/info/player");
        requests.set(requests.get() + 1);
        r#"{"snap":{"name":"player","title":"Remote Player","summary":"Remote summary"}}"#
            .to_owned()
    };
    let loads = std::cell::Cell::new(0);
    let load = || {
        loads.set(loads.get() + 1);
        Catalog::default()
    };
    let mut app = package("snap", "player");
    store.details(&mut app, &cancel, load, reply);
    assert_eq!(app.display_name, "Remote Player");
    assert_eq!(requests.get(), 1);
    assert_eq!(
        store.cached_info(&app).unwrap().description,
        "Remote summary"
    );
    // Rows rebuilt later reuse the fetched name; reopening needs no request.
    let mut row = package("snap", "player");
    store.enrich_cached(&mut row);
    assert_eq!(row.display_name, "Remote Player");
    store.details(&mut row, &cancel, load, reply);
    assert_eq!(requests.get(), 1);
    assert_eq!(loads.get(), 1);

    // A metadata change while the request runs discards its answer.
    let mut app = package("snap", "player");
    store.invalidate();
    store.details(&mut app, &cancel, Catalog::default, |url| {
        store.invalidate();
        reply(url)
    });
    assert_eq!(app.display_name, "player");
    assert!(store.cached_info(&app).is_none());
    let cancelled = Cancellation::default();
    cancelled.cancel();
    store.details(&mut app, &cancelled, Catalog::default, reply);
    assert!(store.cached_info(&app).is_none());

    // Local-only packages are remembered too, within a bounded cache.
    for index in 0..128 {
        let mut local = package("apt", &format!("local-{index}"));
        store.details(&mut local, &cancel, Catalog::default, reply);
        assert_eq!(local.display_name, format!("local-{index}"));
    }
    assert_eq!(store.remote.lock().unwrap().len(), 128);
    store.details(
        &mut package("apt", "overflow"),
        &cancel,
        Catalog::default,
        reply,
    );
    assert_eq!(requests.get(), 2);
    let remote = store.remote.lock().unwrap();
    assert_eq!(
        remote.keys().map(|id| id.name.as_str()).collect::<Vec<_>>(),
        ["overflow"]
    );
}
#[test]
fn host_data_directories_add_desktop_entries_and_skip_relative_paths() {
    use pkgdeck_core::host::{Host, Runtime};
    let temp = pkgdeck_tools::Temp::new();
    let desktop = |dir: &Path, id: &str, name: &str| {
        fs::create_dir_all(dir.join("applications")).unwrap();
        fs::write(
            dir.join("applications").join(format!("{id}.desktop")),
            format!("[Desktop Entry]\nType=Application\nName={name}\n"),
        )
        .unwrap();
    };
    let data_home = temp.0.join("data-home");
    let data_dir = temp.0.join("data-dir");
    desktop(&data_home, "home-app", "Home App");
    desktop(&data_dir, "shared-app", "Shared App");
    // Other files beside the entries, and a catalog link to nothing,
    // are left out.
    fs::write(data_home.join("applications/mimeinfo.cache"), "").unwrap();
    fs::create_dir_all(data_home.join("metainfo")).unwrap();
    std::os::unix::fs::symlink(temp.0.join("gone.xml"), data_home.join("metainfo/gone.xml"))
        .unwrap();
    let dirs = std::env::join_paths([Path::new("relative/share"), &data_dir]).unwrap();
    let host = |data_home: &Path| {
        Host::new(
            Runtime::Native,
            BTreeMap::from([
                ("XDG_DATA_HOME".into(), data_home.into()),
                ("XDG_DATA_DIRS".into(), dirs.clone()),
            ]),
        )
    };
    let root = temp.0.join("root");
    let catalog = Catalog::load(&root, None, Some(&host(&data_home)));
    assert_eq!(
        catalog.find(&package("apt", "home-app")).unwrap().name,
        "Home App"
    );
    assert_eq!(
        catalog.find(&package("apt", "shared-app")).unwrap().name,
        "Shared App"
    );
    assert_eq!(catalog.apps.len(), 2);
    let catalog = Catalog::load(&root, None, Some(&host(Path::new("data-home"))));
    assert!(catalog.find(&package("apt", "home-app")).is_none());
    assert!(catalog.find(&package("apt", "shared-app")).is_some());
    assert!(Catalog::load(&root, None, None).apps.is_empty());
    let empty_host = Host::new(Runtime::Native, BTreeMap::new());
    assert!(Catalog::load(&root, None, Some(&empty_host))
        .apps
        .is_empty());
}
#[test]
fn known_details_stay_when_another_source_fills_the_rest() {
    let mut info = AppInfo {
        icon: Some("/own.png".into()),
        name: "Own".into(),
        description: "Own description".into(),
        homepage: Some("https://own.invalid".into()),
        publisher: Some("Own Studio".into()),
        license: Some("MIT".into()),
        screenshots: vec![Screenshot {
            url: "https://own.invalid/shot.png".into(),
            caption: String::new(),
        }],
    };
    info.fill_missing(&AppInfo {
        icon: Some("/other.png".into()),
        name: "Other".into(),
        license: Some("GPL-3.0".into()),
        ..AppInfo::default()
    });
    assert_eq!(info.icon.as_deref(), Some(Path::new("/own.png")));
    assert_eq!(info.name, "Own");
    assert_eq!(info.license.as_deref(), Some("MIT"));
    assert_eq!(info.screenshots.len(), 1);
    // A row keeps its own icon and takes the catalog's name.
    let mut catalog = Catalog::default();
    catalog.xml(APP);
    let mut row = package("apt", "player-bin");
    row.icon = Some("/row.png".into());
    catalog.enrich(&mut row);
    assert_eq!(row.icon.as_deref(), Some(Path::new("/row.png")));
    assert_eq!(row.display_name, "Example Player");
}
#[test]
fn opening_an_app_asks_its_provider_only_for_missing_screenshots() {
    let store = Store::new();
    let mut catalog = Catalog::default();
    catalog.xml(APP);
    store.catalog.get(|| catalog);
    let mut player = package("flatpak", "org.example.Player");
    player.id.remote = Some("flathub".into());
    // The catalog already shows it, screenshots and all.
    assert!(!store.will_fetch(&player));
    let mut other = package("flatpak", "org.example.Other");
    other.id.remote = Some("flathub".into());
    assert!(store.will_fetch(&other));
}
#[test]
fn opened_details_ask_the_provider_the_sources_name() {
    static ASKED: AtomicBool = AtomicBool::new(false);
    fn fetch(url: &str, _: &Cancellation) -> String {
        assert_eq!(
            url,
            "https://api.snapcraft.io/v2/snaps/info/pkgdeck-sources-fixture"
        );
        ASKED.store(true, Ordering::SeqCst);
        String::new()
    }
    let mut app = package("snap", "pkgdeck-sources-fixture");
    details(
        &mut app,
        &Cancellation::default(),
        Sources {
            catalog: Catalog::default,
            fetch,
        },
    );
    assert!(ASKED.load(Ordering::SeqCst));
}
#[test]
fn catalog_merges_records_and_ignores_unusable_entries() {
    let mut catalog = Catalog::default();
    catalog.insert(
        vec!["org.example.Merged".into()],
        vec![],
        AppInfo {
            name: "Merged".into(),
            license: Some("MIT".into()),
            ..AppInfo::default()
        },
    );
    catalog.insert(
        vec!["org.example.Merged".into()],
        vec![],
        AppInfo {
            description: "Later description".into(),
            ..AppInfo::default()
        },
    );
    let merged = catalog
        .find(&package("flatpak", "org.example.Merged"))
        .unwrap();
    assert_eq!(merged.name, "Merged");
    assert_eq!(merged.description, "Later description");
    assert_eq!(merged.license.as_deref(), Some("MIT"));
    // A record with no identity cannot be found, so it is not stored.
    catalog.insert(vec![String::new()], vec![String::new()], AppInfo::default());
    assert_eq!(catalog.apps.len(), 1);
    assert!(catalog.resolve_icon("player", "unknown-kind").is_none());
    let temp = pkgdeck_tools::Temp::new();
    let binary = temp.0.join("binary.desktop");
    fs::write(&binary, [b'[', 0xff, b']']).unwrap();
    catalog.desktop(&binary);
    assert_eq!(catalog.apps.len(), 1);
}
#[test]
fn screenshot_urls_reject_local_files_and_invalid_addresses() {
    for url in [
        "",
        "https://",
        "file:///private",
        "data:image/png;base64,AAA",
        "https://example.invalid/a b",
        "http://example.invalid/a",
    ] {
        assert!(web_url(url).is_none());
    }
    assert_eq!(
        web_url(" https://example.invalid/a ").as_deref(),
        Some("https://example.invalid/a")
    );
}

#[test]
fn settling_rechecks_until_the_condition_is_true() {
    let checks = std::cell::Cell::new(0);
    settle(|| {
        checks.set(checks.get() + 1);
        checks.get() == 2
    });
    assert_eq!(checks.get(), 2);
}
