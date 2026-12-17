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
    fn remote_cached(&self, package: &Package, generation: u64) -> Option<AppInfo> {
        self.remote
            .lock()
            .unwrap()
            .get(&package.id)
            .filter(|(cached, _)| *cached == generation)
            .map(|(_, info)| info.clone())
    }
    fn cached_info(&self, package: &Package) -> Option<AppInfo> {
        self.remote_cached(package, self.generation())
            .or_else(|| self.catalog.cached()?.find(package).cloned())
    }
    fn will_fetch(&self, package: &Package) -> bool {
        let fetched = self.remote_cached(package, self.generation()).is_some();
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
            .remote_cached(package, self.generation())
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
        if self.remote_cached(package, generation).is_some() {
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
#[path = "metadata_tests.rs"]
mod tests;
