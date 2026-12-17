//! Optional local AppStream presentation metadata. Native package identities
//! remain authoritative; this catalog never supplies package operations.
use pkgdeck_core::{
    package::{Package, PackageId},
    process::Cancellation,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Screenshot {
    pub url: String,
    pub caption: String,
}
#[derive(Clone, Default)]
pub struct AppInfo {
    pub icon: Option<PathBuf>,
    pub name: String,
    pub description: String,
    pub homepage: Option<String>,
    pub publisher: Option<String>,
    pub license: Option<String>,
    pub screenshots: Vec<Screenshot>,
}
impl AppInfo {
    fn fill_missing(&mut self, other: &Self) {
        if self.icon.is_none() {
            self.icon.clone_from(&other.icon);
        }
        if self.name.is_empty() {
            self.name.clone_from(&other.name);
        }
        if self.description.is_empty() {
            self.description.clone_from(&other.description);
        }
        if self.homepage.is_none() {
            self.homepage.clone_from(&other.homepage);
        }
        if self.publisher.is_none() {
            self.publisher.clone_from(&other.publisher);
        }
        if self.license.is_none() {
            self.license.clone_from(&other.license);
        }
        if self.screenshots.is_empty() {
            self.screenshots.clone_from(&other.screenshots);
        }
    }
}
#[derive(Default)]
pub struct Catalog {
    metadata_dir: Option<PathBuf>,
    aliases: BTreeMap<String, String>,
    apps: BTreeMap<String, AppInfo>,
}
#[derive(Default)]
struct CatalogCache {
    generation: AtomicU64,
    snapshot: Mutex<Option<(u64, Arc<Catalog>)>>,
}
impl CatalogCache {
    fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
    fn cached(&self) -> Option<Arc<Catalog>> {
        let current = self.generation.load(Ordering::Acquire);
        self.snapshot
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(generation, _)| *generation == current)
            .map(|(_, catalog)| catalog.clone())
    }
    fn get(&self, load: impl FnOnce() -> Catalog) -> Arc<Catalog> {
        if let Some(catalog) = self.cached() {
            return catalog;
        }
        let generation = self.generation.load(Ordering::Acquire);
        // File reads and parsing run on the worker, outside the publication lock.
        let catalog = Arc::new(load());
        let mut snapshot = self.snapshot.lock().unwrap();
        if self.generation.load(Ordering::Acquire) == generation {
            *snapshot = Some((generation, catalog.clone()));
        }
        catalog
    }
}
/// The local catalog plus provider details fetched for opened packages; a
/// metadata change drops both.
struct Store {
    catalog: CatalogCache,
    remote: Mutex<BTreeMap<PackageId, (u64, AppInfo)>>,
    /// A background load of the catalog is running (see [`warm`]).
    warming: AtomicBool,
}
static STORE: Store = Store::new();
impl Store {
    const fn new() -> Self {
        Self {
            catalog: CatalogCache {
                generation: AtomicU64::new(0),
                snapshot: Mutex::new(None),
            },
            remote: Mutex::new(BTreeMap::new()),
            warming: AtomicBool::new(false),
        }
    }
    fn warm(&'static self, load: fn() -> Catalog) {
        if self.catalog.cached().is_some() || self.warming.swap(true, Ordering::AcqRel) {
            return;
        }
        std::thread::spawn(move || {
            self.catalog.get(load);
            self.warming.store(false, Ordering::Release);
        });
    }
    fn generation(&self) -> u64 {
        self.catalog.generation.load(Ordering::Acquire)
    }
    fn invalidate(&self) {
        self.catalog.invalidate();
        self.remote.lock().unwrap().clear();
    }
    fn cached_info(&self, package: &Package) -> Option<AppInfo> {
        self.remote
            .lock()
            .unwrap()
            .get(&package.id)
            .filter(|(generation, _)| *generation == self.generation())
            .map(|(_, info)| info.clone())
            .or_else(|| self.catalog.cached()?.find(package).cloned())
    }
    fn will_fetch(&self, package: &Package) -> bool {
        let fetched = self
            .remote
            .lock()
            .unwrap()
            .get(&package.id)
            .is_some_and(|(generation, _)| *generation == self.generation());
        !fetched
            && provider_url(package).is_some()
            && self
                .cached_info(package)
                .is_none_or(|info| info.screenshots.is_empty())
    }
    fn enrich_cached(&self, package: &mut Package) {
        if let Some(catalog) = self.catalog.cached() {
            catalog.enrich(package);
        }
        if let Some(info) = self
            .cached_info(package)
            .filter(|info| !info.name.is_empty())
        {
            package.display_name = info.name;
        }
    }
    fn details(
        &self,
        package: &mut Package,
        cancel: &Cancellation,
        load: impl FnOnce() -> Catalog,
        fetch: impl FnOnce(&str) -> String,
    ) {
        self.catalog.get(load);
        self.enrich_cached(package);
        let generation = self.generation();
        if self
            .remote
            .lock()
            .unwrap()
            .get(&package.id)
            .is_some_and(|(cached, _)| *cached == generation)
        {
            return;
        }
        let local = self.cached_info(package).unwrap_or_default();
        // A metadata change during the request makes its answer stale.
        let Some(info) =
            detail_info(package, local, cancel, fetch).filter(|_| self.generation() == generation)
        else {
            return;
        };
        if !info.name.is_empty() {
            package.display_name.clone_from(&info.name);
        }
        let mut remote = self.remote.lock().unwrap();
        if remote.len() >= 128 {
            remote.clear();
        }
        remote.insert(package.id.clone(), (generation, info));
    }
}
fn host_catalog() -> Catalog {
    let host = pkgdeck_core::host::Host::current();
    let home = host.var("HOME").map(PathBuf::from);
    Catalog::load(Path::new("/"), home.as_deref(), Some(&host))
}
pub fn invalidate() {
    STORE.invalidate();
}
pub fn cached_info(package: &Package) -> Option<AppInfo> {
    STORE.cached_info(package)
}
/// Whether opening `package` still asks its provider online (see
/// [`details`]), so more about it is on the way.
pub fn will_fetch(package: &Package) -> bool {
    STORE.will_fetch(package)
}
/// Where the catalog and provider details come from: the running system, or
/// fixtures in tests.
#[derive(Clone, Copy)]
pub struct Sources {
    pub catalog: fn() -> Catalog,
    pub fetch: fn(&str, &Cancellation) -> String,
}
pub const SYSTEM: Sources = Sources {
    catalog: host_catalog,
    fetch: crate::network::fetch,
};
/// Load the local catalog on a background thread unless it is loaded or
/// loading, so the first app page and row names and icons don't wait for
/// it. A metadata change drops it; the next call loads it again.
pub fn warm(sources: Sources) {
    STORE.warm(sources.catalog);
}
pub fn enrich(package: &mut Package, sources: Sources) {
    STORE.catalog.get(sources.catalog);
    enrich_cached(package);
}
pub fn enrich_cached(package: &mut Package) {
    STORE.enrich_cached(package);
}
pub fn details(package: &mut Package, cancel: &Cancellation, sources: Sources) {
    let fetch = |url: &str| (sources.fetch)(url, cancel);
    STORE.details(package, cancel, sources.catalog, fetch);
}
fn detail_info(
    package: &Package,
    mut info: AppInfo,
    cancel: &Cancellation,
    fetch: impl FnOnce(&str) -> String,
) -> Option<AppInfo> {
    if cancel.requested() {
        return None;
    }
    // Searches stay local. Only an opened detail view may use its own provider.
    if info.screenshots.is_empty() {
        if let Some(url) = provider_url(package) {
            if let Some(remote) = provider_info(package, &fetch(&url)) {
                info.fill_missing(&remote);
            }
        }
    }
    (!cancel.requested()).then_some(info)
}
fn provider_url(package: &Package) -> Option<String> {
    let name = &package.id.name;
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
    {
        return None;
    }
    match package.id.backend.as_str() {
        "flatpak" if package.id.remote.as_deref() == Some("flathub") => {
            Some(format!("https://flathub.org/api/v2/appstream/{name}"))
        }
        "snap" => Some(format!("https://api.snapcraft.io/v2/snaps/info/{name}")),
        _ => None,
    }
}
fn description(value: &str) -> String {
    roxmltree::Document::parse(&format!("<description>{value}</description>"))
        .map(|doc| paragraphs(doc.root_element()))
        .unwrap_or_else(|_| {
            if value.contains('<') {
                String::new()
            } else {
                value.into()
            }
        })
}
fn provider_info(package: &Package, text: &str) -> Option<AppInfo> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let (name, summary, body, homepage, publisher, license, shots) =
        match package.id.backend.as_str() {
            "flatpak" if value["id"].as_str() == Some(&package.id.name) => {
                let shots = value["screenshots"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|shot| {
                        let url = shot["sizes"]
                            .as_array()?
                            .iter()
                            .filter_map(|image| {
                                Some((
                                    image["width"].as_u64().unwrap_or(0),
                                    web_url(image["src"].as_str()?)?,
                                ))
                            })
                            .max_by_key(|(width, _)| *width)?
                            .1;
                        Some(Screenshot {
                            url,
                            caption: shot["caption"].as_str().unwrap_or("").into(),
                        })
                    })
                    .take(8)
                    .collect();
                (
                    &value["name"],
                    &value["summary"],
                    &value["description"],
                    &value["urls"]["homepage"],
                    &value["developer_name"],
                    &value["project_license"],
                    shots,
                )
            }
            "snap" if value["snap"]["name"].as_str() == Some(&package.id.name) => {
                let snap = &value["snap"];
                let shots = snap["media"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|shot| shot["type"].as_str() == Some("screenshot"))
                    .filter_map(|shot| {
                        Some(Screenshot {
                            url: web_url(shot["url"].as_str()?)?,
                            caption: String::new(),
                        })
                    })
                    .take(8)
                    .collect();
                (
                    &snap["title"],
                    &snap["summary"],
                    &snap["description"],
                    &snap["store-url"],
                    &snap["publisher"]["display-name"],
                    &snap["license"],
                    shots,
                )
            }
            _ => return None,
        };
    let mut info = AppInfo {
        name: name.as_str().unwrap_or("").into(),
        description: description(body.as_str().unwrap_or("")),
        homepage: homepage.as_str().and_then(web_url),
        screenshots: shots,
        icon: None,
        publisher: publisher.as_str().map(str::to_owned),
        license: license.as_str().map(str::to_owned),
    };
    if info.description.is_empty() {
        info.description = summary.as_str().unwrap_or("").into();
    }
    Some(info)
}
fn web_url(value: &str) -> Option<String> {
    let value = value.trim();
    (value.starts_with("https://") && value.len() > 8 && !value.chars().any(char::is_whitespace))
        .then(|| value.to_owned())
}
fn image_url(value: &str, base: Option<&str>) -> Option<String> {
    let value = value.trim();
    if value.contains(':') {
        return web_url(value);
    }
    if value.is_empty() || value.starts_with("//") {
        return None;
    }
    let base = web_url(base?)?;
    web_url(&format!(
        "{}/{}",
        base.trim_end_matches('/'),
        value.trim_start_matches('/')
    ))
}
fn stem(value: &str) -> &str {
    value.strip_suffix(".desktop").unwrap_or(value)
}
/// Whether `node` and everything around it is English or untagged.
fn english(node: roxmltree::Node<'_, '_>) -> bool {
    !node.ancestors().any(|ancestor| {
        ancestor
            .attribute(("http://www.w3.org/XML/1998/namespace", "lang"))
            .is_some_and(|lang| lang != "en")
    })
}
/// An AppStream description as text: paragraphs a blank line apart, and
/// list items one per line, bulleted or numbered.
fn paragraphs(node: roxmltree::Node<'_, '_>) -> String {
    let mut blocks = vec![];
    let mut loose = String::new();
    let end_loose = |loose: &mut String, blocks: &mut Vec<String>| {
        let text = loose.split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            blocks.push(text);
        }
        loose.clear();
    };
    for child in node.children().filter(|child| english(*child)) {
        if child.has_tag_name("ul") || child.has_tag_name("ol") {
            end_loose(&mut loose, &mut blocks);
            let items: Vec<_> = child
                .children()
                .filter(|item| item.has_tag_name("li") && english(*item))
                .map(plain)
                .filter(|item| !item.is_empty())
                .enumerate()
                .map(|(at, item)| {
                    if child.has_tag_name("ol") {
                        format!("{}. {item}", at + 1)
                    } else {
                        format!("• {item}")
                    }
                })
                .collect();
            if !items.is_empty() {
                blocks.push(items.join("\n"));
            }
        } else if child.has_tag_name("p") {
            end_loose(&mut loose, &mut blocks);
            loose = plain(child);
            end_loose(&mut loose, &mut blocks);
        } else {
            loose.push(' ');
            loose.push_str(&plain(child));
        }
    }
    end_loose(&mut loose, &mut blocks);
    blocks.join("\n\n")
}
fn plain(node: roxmltree::Node<'_, '_>) -> String {
    let mut text = String::new();
    for node in node.descendants() {
        if !english(node) {
            continue;
        }
        if node.is_text() {
            text.push_str(node.text().unwrap_or_default());
        } else if node.has_tag_name("p") || node.has_tag_name("li") || node.has_tag_name("br") {
            text.push(' ');
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// AppStream application components. Catalogs such as Flathub still use
/// the legacy `desktop` type for some apps (Firefox among them); add-ons,
/// runtimes, and fonts are not apps and never rename packages.
fn app_component(kind: &str) -> bool {
    matches!(
        kind,
        "desktop-application" | "desktop" | "console-application"
    )
}
fn child<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    tag: &str,
) -> Option<roxmltree::Node<'a, 'input>> {
    node.children()
        .filter(|n| n.has_tag_name(tag))
        .find(|n| {
            n.attribute(("http://www.w3.org/XML/1998/namespace", "lang"))
                .is_none()
        })
        .or_else(|| {
            node.children().find(|n| {
                n.has_tag_name(tag)
                    && n.attribute(("http://www.w3.org/XML/1998/namespace", "lang")) == Some("en")
            })
        })
}
fn localized(value: &yaml_serde::Value) -> String {
    value
        .as_str()
        .or_else(|| value["C"].as_str())
        .or_else(|| value["en"].as_str())
        .unwrap_or("")
        .to_owned()
}
impl Catalog {
    pub fn find(&self, package: &Package) -> Option<&AppInfo> {
        if !matches!(
            package.id.backend.as_str(),
            "apt" | "dnf" | "pacman" | "zypper" | "flatpak" | "snap" | "appimage"
        ) {
            return None;
        }
        let key = package
            .component_ids
            .iter()
            .find_map(|id| self.aliases.get(&format!("id:{}", stem(id))))
            .or_else(|| {
                self.aliases.get(&format!(
                    "source:{}:{}",
                    package.id.backend, package.id.name
                ))
            })
            .or_else(|| self.aliases.get(&format!("id:{}", stem(&package.id.name))))
            .or_else(|| {
                (package.id.backend != "flatpak")
                    .then(|| self.aliases.get(&format!("pkg:{}", package.id.name)))
                    .flatten()
            })?;
        self.apps.get(key)
    }
    pub fn enrich(&self, package: &mut Package) {
        if let Some(info) = self.find(package) {
            if package.icon.is_none() {
                package.icon.clone_from(&info.icon);
            }
            if !info.name.is_empty() {
                package.display_name.clone_from(&info.name);
            }
        }
    }
    /// Stores `info` in the record its ids or packages already lead to, or
    /// in a new one, and returns that record's key.
    fn insert(
        &mut self,
        ids: Vec<String>,
        packages: Vec<String>,
        mut info: AppInfo,
    ) -> Option<String> {
        let keys: Vec<_> = ids
            .into_iter()
            .filter(|s| !s.is_empty())
            .map(|id| format!("id:{}", stem(&id)))
            .chain(
                packages
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .map(|name| format!("pkg:{name}")),
            )
            .collect();
        let canonical = keys
            .iter()
            .find_map(|key| self.aliases.get(key))
            .cloned()
            .or_else(|| keys.first().cloned())?;
        if let Some(previous) = self.apps.get(&canonical) {
            info.fill_missing(previous);
        }
        self.apps.insert(canonical.clone(), info);
        for key in keys {
            self.aliases.insert(key, canonical.clone());
        }
        Some(canonical)
    }
    fn resolve_icon(&self, name: &str, kind: &str) -> Option<PathBuf> {
        match kind {
            "remote" => web_url(name).map(PathBuf::from),
            "cached" => {
                if Path::new(name).components().count() != 1 || name == ".." {
                    return None;
                }
                let directory = self.metadata_dir.as_ref()?;
                for size in ["128x128", "64x64", "48x48"] {
                    let path = directory.join("icons").join(size).join(name);
                    if path.is_file() {
                        return Some(path);
                    }
                }
                None
            }
            "stock" | "local" => pkgdeck_core::backends::themed_icon(
                std::env::var_os("HOME").as_deref().map(Path::new),
                name,
            ),
            _ => None,
        }
    }
    pub(crate) fn xml(&mut self, text: &str) {
        let Ok(doc) = roxmltree::Document::parse(text) else {
            return;
        };
        let media_base = doc.root_element().attribute("media_baseurl");
        for component in doc.descendants().filter(|n| {
            n.has_tag_name("component") && n.attribute("type").is_some_and(app_component)
        }) {
            let Some(id) = child(component, "id").and_then(|n| n.text()) else {
                continue;
            };
            let mut ids = vec![id.to_owned()];
            ids.extend(
                component
                    .children()
                    .filter(|n| {
                        n.has_tag_name("launchable") && n.attribute("type") == Some("desktop-id")
                    })
                    .filter_map(|n| n.text().map(str::to_owned)),
            );
            let packages = component
                .children()
                .filter(|n| n.has_tag_name("pkgname"))
                .filter_map(|n| n.text().map(str::to_owned))
                .collect();
            let mut screenshots = Vec::new();
            for shot in component
                .descendants()
                .filter(|n| n.has_tag_name("screenshot"))
            {
                if let Some(url) = shot
                    .children()
                    .filter(|n| {
                        n.has_tag_name("image") && n.attribute("type").is_none_or(|t| t == "source")
                    })
                    .filter_map(|n| n.text().and_then(|url| image_url(url, media_base)))
                    .next()
                {
                    if !screenshots.iter().any(|s: &Screenshot| s.url == url) {
                        screenshots.push(Screenshot {
                            url,
                            caption: child(shot, "caption").map(plain).unwrap_or_default(),
                        });
                    }
                }
                if screenshots.len() == 8 {
                    break;
                }
            }
            self.insert(
                ids,
                packages,
                AppInfo {
                    name: child(component, "name").map(plain).unwrap_or_default(),
                    description: child(component, "description")
                        .map(paragraphs)
                        .unwrap_or_default(),
                    homepage: component
                        .children()
                        .find(|n| n.has_tag_name("url") && n.attribute("type") == Some("homepage"))
                        .and_then(|n| n.text())
                        .and_then(web_url),
                    publisher: child(component, "developer_name")
                        .map(plain)
                        .filter(|name| !name.is_empty()),
                    license: child(component, "project_license")
                        .map(plain)
                        .filter(|name| !name.is_empty()),
                    icon: component
                        .children()
                        .filter(|node| node.has_tag_name("icon"))
                        .find_map(|node| {
                            self.resolve_icon(
                                node.text()?,
                                node.attribute("type").unwrap_or("stock"),
                            )
                        }),
                    screenshots,
                },
            );
        }
    }
    fn yaml(&mut self, text: &str) {
        let mut media_base = None;
        for document in yaml_serde::Deserializer::from_str(text) {
            let Ok(value) = yaml_serde::Value::deserialize(document) else {
                break;
            };
            if value["File"].as_str() == Some("DEP-11") {
                media_base = value["MediaBaseUrl"].as_str().and_then(web_url);
                continue;
            }
            if !value["Type"].as_str().is_some_and(app_component) {
                continue;
            }
            let Some(id) = value["ID"].as_str() else {
                continue;
            };
            let screenshots = value["Screenshots"]
                .as_sequence()
                .into_iter()
                .flatten()
                .filter_map(|shot| {
                    Some(Screenshot {
                        url: image_url(
                            shot["source-image"]["url"].as_str()?,
                            media_base.as_deref(),
                        )?,
                        caption: localized(&shot["caption"]),
                    })
                })
                .take(8)
                .collect();
            let ids = std::iter::once(id.to_owned())
                .chain(
                    value["Launchable"]["desktop-id"]
                        .as_sequence()
                        .into_iter()
                        .flatten()
                        .filter_map(|id| id.as_str().map(str::to_owned)),
                )
                .collect();
            self.insert(
                ids,
                value["Package"]
                    .as_str()
                    .map(str::to_owned)
                    .into_iter()
                    .collect(),
                AppInfo {
                    name: localized(&value["Name"]),
                    // DEP-11 descriptions contain markup; render its text, never HTML.
                    description: roxmltree::Document::parse(&format!(
                        "<description>{}</description>",
                        localized(&value["Description"])
                    ))
                    .map(|d| paragraphs(d.root_element()))
                    .unwrap_or_default(),
                    homepage: value["Url"]["homepage"].as_str().and_then(web_url),
                    publisher: Some(localized(&value["DeveloperName"]))
                        .filter(|name| !name.is_empty()),
                    license: value["ProjectLicense"].as_str().map(str::to_owned),
                    icon: value["Icon"]["stock"]
                        .as_str()
                        .and_then(|name| self.resolve_icon(name, "stock"))
                        .or_else(|| {
                            value["Icon"]["cached"]
                                .as_sequence()
                                .into_iter()
                                .flatten()
                                .find_map(|icon| {
                                    self.resolve_icon(icon["name"].as_str()?, "cached")
                                })
                        }),
                    screenshots,
                },
            );
        }
    }
    fn desktop(&mut self, path: &Path) {
        let Ok(file) = fs::File::open(path) else {
            return;
        };
        let mut text = String::new();
        if file.take(1024 * 1024).read_to_string(&mut text).is_err() {
            return;
        }
        let mut fields = BTreeMap::new();
        let mut entry = false;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                entry = line == "[Desktop Entry]";
            } else if entry && !line.starts_with('#') {
                if let Some((key, value)) = line.split_once('=') {
                    fields.insert(key.trim(), value.trim());
                }
            }
        }
        if fields.get("Type") != Some(&"Application")
            || fields.get("Hidden") == Some(&"true")
            || fields.get("NoDisplay") == Some(&"true")
        {
            return;
        }
        let (Some(name), Some(id)) = (
            fields.get("Name").filter(|name| !name.is_empty()),
            path.file_stem().and_then(|name| name.to_str()),
        ) else {
            return;
        };
        let mut ids = vec![id.to_owned()];
        if let Some(flatpak) = fields.get("X-Flatpak") {
            ids.push((*flatpak).into());
        }
        let key = self.insert(
            ids,
            vec![],
            AppInfo {
                icon: fields
                    .get("Icon")
                    .and_then(|name| self.resolve_icon(name, "stock")),
                name: (*name).into(),
                description: fields.get("Comment").unwrap_or(&"").to_string(),
                ..AppInfo::default()
            },
        );
        // The snap it belongs to finds the same record by its name.
        if let (Some(snap), Some(key)) = (fields.get("X-SnapInstanceName"), key) {
            self.aliases.insert(format!("source:snap:{snap}"), key);
        }
    }
    /// Reads catalogs under `root`. The running host's environment adds its
    /// XDG data directories and maps paths into a Flatpak sandbox.
    fn load(root: &Path, home: Option<&Path>, host: Option<&pkgdeck_core::host::Host>) -> Self {
        let mut files = BTreeSet::new();
        let mut catalog = Self::default();
        let path = |relative: &str| {
            let path = root.join(relative);
            host.map_or_else(|| path.clone(), |host| host.filesystem_path(&path))
        };
        let mut data_dirs = vec![
            path("usr/share"),
            path("usr/local/share"),
            path("var/lib/flatpak/exports/share"),
            path("var/lib/snapd/desktop"),
        ];
        if let Some(home) = home {
            data_dirs.push(home.join(".local/share"));
            data_dirs.push(home.join(".local/share/flatpak/exports/share"));
        }
        if let Some(host) = host {
            if let Some(path) = host
                .var("XDG_DATA_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
            {
                data_dirs.push(path);
            }
            if let Some(paths) = host.var("XDG_DATA_DIRS") {
                data_dirs.extend(
                    std::env::split_paths(&paths)
                        .filter(|p| p.is_absolute())
                        .map(|path| host.filesystem_path(&path)),
                );
            }
        }
        for dir in data_dirs {
            for file in entries(&dir.join("applications")) {
                if file
                    .extension()
                    .is_some_and(|extension| extension == "desktop")
                {
                    catalog.desktop(&file);
                }
            }
            collect_files(&dir.join("metainfo"), &mut files);
            collect_files(&dir.join("appdata"), &mut files);
        }
        for dir in [
            "var/lib/swcatalog/xml",
            "var/cache/swcatalog/xml",
            "var/cache/swcatalog/yaml",
            "usr/share/swcatalog/xml",
            "usr/share/swcatalog/yaml",
            "var/cache/app-info/yaml",
            "var/lib/app-info/xmls",
            "var/cache/app-info/xmls",
            "var/lib/apt/lists",
        ] {
            collect_files(&path(dir), &mut files);
        }
        let mut flatpak = vec![path("var/lib/flatpak/appstream")];
        if let Some(home) = home {
            flatpak.push(home.join(".local/share/flatpak/appstream"));
        }
        for path in flatpak {
            for remote in entries(&path) {
                for arch in entries(&remote) {
                    collect_files(&arch.join("active"), &mut files);
                }
            }
        }
        for path in files {
            let Some(text) = read_catalog(&path) else {
                continue;
            };
            catalog.metadata_dir = path.parent().map(Path::to_path_buf);
            if path.to_string_lossy().contains(".xml") {
                catalog.xml(&text);
            } else {
                catalog.yaml(&text);
            }
        }
        catalog
    }
}
/// Reads one catalog file, decompressing `.gz`, up to a bounded size.
fn read_catalog(path: &Path) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let reader: Box<dyn Read> = if path.extension().is_some_and(|ext| ext == "gz") {
        Box::new(flate2::read::GzDecoder::new(file))
    } else {
        Box::new(file)
    };
    let mut text = String::new();
    // Bound decompression and allocation for optional metadata.
    reader
        .take(64 * 1024 * 1024 + 1)
        .read_to_string(&mut text)
        .ok()
        .filter(|_| text.len() <= 64 * 1024 * 1024)?;
    Some(text)
}
fn entries(path: &Path) -> Vec<PathBuf> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect()
}
fn collect_files(path: &Path, files: &mut BTreeSet<PathBuf>) {
    for file in entries(path) {
        if file.extension().is_some_and(|ext| ext == "gz") && file.with_extension("").is_file() {
            continue;
        }
        let name = file.to_string_lossy();
        if [".xml", ".xml.gz", ".yml", ".yaml", ".yml.gz", ".yaml.gz"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
        {
            if let Ok(canonical) = file.canonicalize() {
                files.insert(canonical);
            }
        }
    }
}

#[cfg(test)]
mod tests {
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
        let dir =
            std::env::temp_dir().join(format!("pkgdeck-catalog-icons-{}", std::process::id()));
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
            .map(|n| {
                format!("<screenshot><image>https://example.invalid/{n}.png</image></screenshot>")
            })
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
        gzip.write_all(b"Type: desktop-application\nID: org.example.Dep\nPackage: dep\nName: Dependency Browser\n").unwrap();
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
        assert!(
            provider_info(&package("snap", "other"), r#"{"snap":{"name":"player"}}"#).is_none()
        );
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
}
