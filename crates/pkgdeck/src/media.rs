//! App icons and screenshots from the web. Each HTTPS image downloads once
//! with curl, on its own thread, and stays on disk for a week under
//! `~/.cache/pkgdeck/media`, which is kept under 64 MB.

use gpui::{Image, ImageFormat};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

const WEEK: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const FILE_LIMIT: u64 = 16 * 1024 * 1024;
const CACHE_LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Clone)]
enum Entry {
    Loading,
    Ready(Arc<Image>),
    Failed(String),
}

/// Concurrent HTTPS image download limit so scrolling never floods `curl`.
const MAX_CONCURRENT_DOWNLOADS: usize = 6;

#[derive(Default)]
struct Slots {
    active: Mutex<usize>,
    available: std::sync::Condvar,
}

impl Slots {
    fn acquire(&self) {
        let mut active = self.active.lock().expect("media slots lock");
        while *active >= MAX_CONCURRENT_DOWNLOADS {
            active = self.available.wait(active).expect("media slots lock");
        }
        *active += 1;
    }

    fn release(&self) {
        let mut active = self.active.lock().expect("media slots lock");
        *active = active.saturating_sub(1);
        self.available.notify_one();
    }
}

pub struct WebLoader {
    directory: Option<PathBuf>,
    curl: PathBuf,
    entries: Arc<Mutex<HashMap<String, Entry>>>,
    slots: Arc<Slots>,
}

/// Where images are kept: `$XDG_CACHE_HOME/pkgdeck/media`, else
/// `~/.cache/pkgdeck/media`. None for root, which must not fill a cache
/// another person may own, or when `PKGDECK_NO_CACHE` is set.
pub fn cache_directory(
    root: bool,
    var: impl Fn(&str) -> Option<String>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    if root || var("PKGDECK_NO_CACHE").is_some() {
        return None;
    }
    var("XDG_CACHE_HOME")
        .filter(|dir| dir.starts_with('/'))
        .map(PathBuf::from)
        .or_else(|| home.map(|home| home.join(".cache")))
        .map(|dir| dir.join("pkgdeck/media"))
}

/// The cached file for `url`.
fn cache_file(directory: &Path, url: &str) -> PathBuf {
    directory.join(hex::encode(Sha256::digest(url.as_bytes())))
}

fn fresh(path: &Path, now: SystemTime) -> bool {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .is_ok_and(|modified| now.duration_since(modified).unwrap_or_default() < WEEK)
}

/// Drops expired files, then the oldest until the folder fits its limit.
pub fn trim(directory: &Path, now: SystemTime, limit: u64) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            let modified = meta.modified().ok()?;
            meta.is_file().then(|| (modified, meta.len(), entry.path()))
        })
        .collect();
    files.sort();
    let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
    for (modified, size, path) in files {
        let expired = now.duration_since(modified).unwrap_or_default() >= WEEK;
        if (expired || total > limit) && std::fs::remove_file(&path).is_ok() {
            total -= size;
        }
    }
}

/// Downloads `url` into `target`: HTTPS only, within 15 seconds and 16 MB.
fn download(curl: &Path, url: &str, target: &Path) -> Result<Vec<u8>, String> {
    let partial = target.with_extension("partial");
    let status = Command::new(curl)
        .args([
            "--silent",
            "--fail",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            "15",
            "--max-filesize",
        ])
        .arg(FILE_LIMIT.to_string())
        .arg("--output")
        .arg(&partial)
        .arg("--")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| error.to_string())?;
    if !status.success() {
        let _ = std::fs::remove_file(&partial);
        return Err(format!("couldn't download {url}"));
    }
    let bytes = std::fs::read(&partial).map_err(|error| error.to_string())?;
    let _ = std::fs::rename(&partial, target);
    Ok(bytes)
}

impl WebLoader {
    pub fn new(directory: Option<PathBuf>) -> Self {
        Self::with_curl(directory, "curl".into())
    }

    fn with_curl(directory: Option<PathBuf>, curl: PathBuf) -> Self {
        if let Some(directory) = &directory {
            let _ = std::fs::create_dir_all(directory);
            trim(directory, SystemTime::now(), CACHE_LIMIT);
        }
        Self {
            directory,
            curl,
            entries: Arc::default(),
            slots: Arc::default(),
        }
    }
}

/// GPUI decodes the image asynchronously. Sniff the bytes because a URL
/// (especially one served by a package registry) need not have an extension.
fn image(bytes: Vec<u8>) -> Result<Arc<Image>, String> {
    let format = match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Png) => ImageFormat::Png,
        Ok(image::ImageFormat::Jpeg) => ImageFormat::Jpeg,
        Ok(image::ImageFormat::Gif) => ImageFormat::Gif,
        Ok(image::ImageFormat::WebP) => ImageFormat::Webp,
        _ if bytes.windows(4).take(4096).any(|part| part == b"<svg") => ImageFormat::Svg,
        _ => return Err("Unsupported image format".into()),
    };
    Ok(Arc::new(Image::from_bytes(format, bytes)))
}

impl WebLoader {
    /// Starts each HTTPS download once. Pending images wake the window when
    /// ready. Paths go through GPUI's file loader instead.
    pub fn load(&self, uri: &str) -> Result<Option<Arc<Image>>, String> {
        if !uri.starts_with("https://") {
            return Err("An HTTPS URL is required".into());
        }
        let mut entries = self.entries.lock().expect("media lock");
        match entries.get(uri) {
            Some(Entry::Ready(image)) => return Ok(Some(image.clone())),
            Some(Entry::Failed(error)) => return Err(error.clone()),
            Some(Entry::Loading) => return Ok(None),
            None => {}
        }
        entries.insert(uri.to_owned(), Entry::Loading);
        drop(entries);
        let (url, entries, slots) = (uri.to_owned(), self.entries.clone(), self.slots.clone());
        let (directory, curl) = (self.directory.clone(), self.curl.clone());
        std::thread::spawn(move || {
            slots.acquire();
            let cached = directory.as_ref().map(|dir| cache_file(dir, &url));
            let result = match &cached {
                Some(file) if fresh(file, SystemTime::now()) => {
                    std::fs::read(file).map_err(|error| error.to_string())
                }
                Some(file) => download(&curl, &url, file),
                None => {
                    let file = std::env::temp_dir()
                        .join(format!("pkgdeck-media-{}", std::process::id()))
                        .join(hex::encode(Sha256::digest(url.as_bytes())));
                    let _ = std::fs::create_dir_all(file.parent().expect("parent"));
                    let result = download(&curl, &url, &file);
                    let _ = std::fs::remove_file(&file);
                    result
                }
            };
            slots.release();
            let entry = match result.and_then(image) {
                Ok(image) => Entry::Ready(image),
                Err(error) => Entry::Failed(error),
            };
            entries.lock().expect("media lock").insert(url, entry);
            crate::wake();
        });
        Ok(None)
    }

    pub fn forget(&self, uri: &str) {
        self.entries.lock().expect("media lock").remove(uri);
    }

    pub fn forget_all(&self) {
        self.entries.lock().expect("media lock").clear();
    }

    pub fn byte_size(&self) -> usize {
        self.entries
            .lock()
            .expect("media lock")
            .values()
            .map(|entry| match entry {
                Entry::Ready(image) => image.bytes.len(),
                _ => 0,
            })
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pkgdeck-media-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn images_are_cached_for_people_who_ask_for_it() {
        let vars = |cache: Option<&'static str>, off: bool| {
            move |key: &str| match key {
                "XDG_CACHE_HOME" => cache.map(String::from),
                "PKGDECK_NO_CACHE" if off => Some("1".into()),
                _ => None,
            }
        };
        let home = Path::new("/home/someone");
        assert_eq!(
            cache_directory(false, vars(Some("/var/cache/someone"), false), Some(home)),
            Some(PathBuf::from("/var/cache/someone/pkgdeck/media"))
        );
        assert_eq!(
            cache_directory(false, vars(Some("relative"), false), Some(home)),
            Some(PathBuf::from("/home/someone/.cache/pkgdeck/media"))
        );
        assert_eq!(cache_directory(false, vars(None, false), None), None);
        assert_eq!(
            cache_directory(true, vars(Some("/var/cache/someone"), false), Some(home)),
            None
        );
        assert_eq!(
            cache_directory(false, vars(Some("/var/cache/someone"), true), Some(home)),
            None
        );
    }

    #[test]
    fn images_stay_fresh_for_a_week() {
        let dir = temp("fresh");
        let path = dir.join("image");
        std::fs::write(&path, b"image").unwrap();
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        let day = Duration::from_secs(24 * 60 * 60);
        assert!(fresh(&path, modified + 6 * day));
        assert!(!fresh(&path, modified + 7 * day));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn downloads_stop_at_sixteen_megabytes() {
        let dir = temp("limit");
        // A stand-in for curl that keeps its arguments and fails.
        let curl = dir.join("curl");
        pkgdeck_core::test_support::write_executable(
            &curl,
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args\"\nexit 22\n",
        )
        .unwrap();
        assert!(download(&curl, "https://example.invalid/big.png", &dir.join("big")).is_err());
        let args = std::fs::read_to_string(dir.join("curl.args")).unwrap();
        let args: Vec<&str> = args.lines().collect();
        let at = args
            .iter()
            .position(|arg| *arg == "--max-filesize")
            .expect("a size limit");
        assert_eq!(args[at + 1], (16 * 1024 * 1024).to_string());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn trimming_drops_expired_then_oldest() {
        let dir = temp("trim");
        let now = SystemTime::now();
        for (name, age, size) in [("old", 8, 10), ("a", 2, 40), ("b", 1, 40), ("c", 0, 40)] {
            let path = dir.join(name);
            std::fs::write(&path, vec![0u8; size]).unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(now - Duration::from_secs(age * 24 * 60 * 60))
                .unwrap();
        }
        trim(&dir, now, 100);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["b", "c"]);
        trim(&dir.join("missing"), now, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn wait_ready(loader: &WebLoader, url: &str) -> Result<Arc<Image>, String> {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(image) = loader.load(url)? {
                return Ok(image);
            }
            assert!(
                std::time::Instant::now() < deadline,
                "image did not finish loading: {url}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn detection_uses_the_image_not_the_file_extension() {
        for (bytes, expected) in [
            (b"\x89PNG\r\n\x1a\n".as_slice(), ImageFormat::Png),
            (b"\xff\xd8\xff", ImageFormat::Jpeg),
            (b"GIF89a", ImageFormat::Gif),
            (b"RIFF....WEBP", ImageFormat::Webp),
            (b"<?xml version='1.0'?><svg/>", ImageFormat::Svg),
        ] {
            assert_eq!(image(bytes.to_vec()).expect("supported").format, expected);
        }
        assert!(image(b"not an image".to_vec()).is_err());
    }

    #[test]
    fn images_download_once_and_come_from_disk_after() {
        let dir = temp("download");
        // A stand-in for curl that writes its URL to the --output file.
        let curl = dir.join("curl");
        pkgdeck_core::test_support::write_executable(
            &curl,
            "#!/bin/sh\nwhile [ \"$1\" != --output ]; do shift; done\nout=$2; shift 3\n\
             case \"$1\" in *fail*) exit 22;; esac\necho \"$1\" >> \"$out.count\"; printf GIF89a%s \"$1\" > \"$out\"\n",
        )
        .unwrap();
        let cache = dir.join("cache");
        let loader = WebLoader::with_curl(Some(cache.clone()), curl.clone());
        let url = "https://example.invalid/icon.png";
        assert!(matches!(loader.load(url), Ok(None)));
        assert_eq!(loader.byte_size(), 0, "nothing counts while loading");
        let loaded = wait_ready(&loader, url).expect("from curl");
        assert_eq!(loaded.bytes, format!("GIF89a{url}").as_bytes());
        assert!(Arc::ptr_eq(
            &loaded,
            &wait_ready(&loader, url).expect("same image")
        ));
        assert!(WebLoader::new(None).directory.is_none());
        assert_eq!(loader.byte_size(), url.len() + 6);
        // A second loader reads the file without downloading.
        let again = WebLoader::with_curl(Some(cache.clone()), curl.clone());
        assert!(wait_ready(&again, url).is_ok());
        let count = cache_file(&cache, url).with_extension("partial.count");
        assert_eq!(std::fs::read_to_string(count).unwrap().lines().count(), 1);
        // Failures are remembered until forgotten.
        assert!(wait_ready(&loader, "https://example.invalid/fail.png").is_err());
        loader.forget("https://example.invalid/fail.png");
        assert!(
            matches!(loader.load("https://example.invalid/fail.png"), Ok(None)),
            "a forgotten failure is tried again"
        );
        assert!(wait_ready(&loader, "https://example.invalid/fail.png").is_err());
        loader.forget_all();
        assert_eq!(loader.byte_size(), 0);
        // Other schemes belong to other loaders.
        assert!(loader.load("file:///x.png").is_err());
        assert!(loader.load("http://x/y.png").is_err());
        // Without a cache folder images still load.
        let uncached = WebLoader::with_curl(None, curl);
        assert!(wait_ready(&uncached, url).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_loader_keeps_the_cache_under_sixty_four_megabytes() {
        let dir = temp("cache-limit");
        let now = SystemTime::now();
        let file = |name: &str, size: u64, age: u64| {
            let file = std::fs::File::create(dir.join(name)).unwrap();
            // Sparse: the size counts, the disk stays empty.
            file.set_len(size).unwrap();
            file.set_modified(now - Duration::from_secs(age)).unwrap();
        };
        let left = || {
            let mut names: Vec<String> = std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        file("old", 64 * 1024 * 1024 - 10, 60);
        file("new", 10, 0);
        let _ = WebLoader::with_curl(Some(dir.clone()), "curl".into());
        assert_eq!(left(), ["new", "old"], "exactly 64 MB stays");
        file("newest", 1, 0);
        let _ = WebLoader::with_curl(Some(dir.clone()), "curl".into());
        assert_eq!(
            left(),
            ["new", "newest"],
            "one byte more lets the oldest go"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_curl_is_the_download_error() {
        let dir = temp("no-curl");
        let error = download(
            std::path::Path::new("/pkgdeck-missing-curl"),
            "https://example.invalid/a.png",
            &dir.join("out"),
        )
        .unwrap_err();
        assert!(error.contains("No such file or directory"), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn slots_bound_concurrent_downloads() {
        let slots = Arc::new(Slots::default());
        let waiter_slots = Arc::clone(&slots);
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (acquired_tx, acquired_rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            // A broken limiter can block even the first free slot.
            for _ in 0..MAX_CONCURRENT_DOWNLOADS {
                waiter_slots.acquire();
            }
            entered_tx.send(()).expect("signal full capacity");
            waiter_slots.acquire();
            acquired_tx.send(()).unwrap();
            waiter_slots.release();
        });
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("all free slots can be acquired");
        assert!(acquired_rx.recv_timeout(Duration::from_millis(30)).is_err());
        slots.release();
        acquired_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        handle.join().unwrap();
        for _ in 1..MAX_CONCURRENT_DOWNLOADS {
            slots.release();
        }
    }
}
