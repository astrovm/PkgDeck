//! What a Flatpak bundle installs, read from its header: the app's ref and
//! the version its AppStream data names. A bundle is one GVariant, an OSTree
//! static delta whose first member, an `a{sv}`, holds `ref` and `appdata`
//! next to the inline delta parts. Only those two entries are read, so even
//! a large bundle costs a few small reads.
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Entries the header may have; real bundles have about ten.
const MAX_ENTRIES: u64 = 4096;
const MAX_KEY: u64 = 256;
const MAX_REF: u64 = 1024;
/// The compressed AppStream data, and the most it may grow to.
const MAX_APPDATA: u64 = 4 * 1024 * 1024;
const MAX_APPDATA_XML: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Bundle {
    /// The app's ID, such as `org.example.App`.
    pub id: String,
    pub arch: String,
    pub branch: String,
    /// The newest release the bundle's AppStream data names, if any.
    pub version: Option<String>,
}

pub fn read(path: &Path) -> Result<Bundle, String> {
    let mut file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let len = file.metadata().map_err(|error| error.to_string())?.len();
    read_from(&mut file, len)
}

/// How many bytes each framing offset of a `len`-byte container takes.
fn offset_size(len: u64) -> u64 {
    match len {
        0 => 0,
        1..=0xff => 1,
        0x100..=0xffff => 2,
        0x1_0000..=0xffff_ffff => 4,
        _ => 8,
    }
}

fn align8(at: u64) -> u64 {
    at.div_ceil(8) * 8
}

fn read_at(reader: &mut (impl Read + Seek), at: u64, len: u64) -> Result<Vec<u8>, String> {
    let mut bytes = vec![0; usize::try_from(len).map_err(|_| malformed())?];
    reader
        .seek(SeekFrom::Start(at))
        .and_then(|_| reader.read_exact(&mut bytes))
        .map_err(|_| malformed())?;
    Ok(bytes)
}

fn offset_at(reader: &mut (impl Read + Seek), at: u64, size: u64) -> Result<u64, String> {
    Ok(decode_offset(&read_at(reader, at, size)?))
}

fn decode_offset(bytes: &[u8]) -> u64 {
    let mut padded = [0; 8];
    let size = bytes.len().min(padded.len());
    padded[..size].copy_from_slice(&bytes[..size]);
    u64::from_le_bytes(padded)
}

fn malformed() -> String {
    "not a Flatpak bundle".into()
}

pub(crate) fn read_from(reader: &mut (impl Read + Seek), len: u64) -> Result<Bundle, String> {
    let size = offset_size(len);
    if len <= size {
        return Err(malformed());
    }
    // The last framing offset of the whole bundle ends its first member.
    let dict_end = offset_at(reader, len - size, size)?;
    let size = offset_size(dict_end);
    if dict_end <= size || dict_end > len - offset_size(len) {
        return Err(malformed());
    }
    // An array's last offset ends its last entry, where its offsets start.
    let table = offset_at(reader, dict_end - size, size)?;
    if table >= dict_end
        || !(dict_end - table).is_multiple_of(size)
        || (dict_end - table) / size > MAX_ENTRIES
    {
        return Err(malformed());
    }
    let offsets = read_at(reader, table, dict_end - table)?;
    let (mut reference, mut appdata) = (None, None);
    let mut start = 0;
    for offset in offsets.chunks(size as usize) {
        let end = decode_offset(offset);
        let entry = align8(start);
        if end < entry || end > table {
            return Err(malformed());
        }
        let (key, value) = entry_value(reader, entry, end - entry)?;
        let typed = |ty: &[u8]| value.filter(|v| v.ty == ty).map(|v| v.bytes);
        match key.as_slice() {
            b"ref" => reference = typed(b"s"),
            b"appdata" => appdata = typed(b"ay"),
            _ => {}
        }
        start = end;
    }
    let reference = reference.ok_or_else(|| "the bundle names no app".to_owned())?;
    let reference = reference
        .strip_suffix(b"\0")
        .and_then(|text| std::str::from_utf8(text).ok())
        .ok_or_else(malformed)?;
    let [kind, id, arch, branch] = reference.split('/').collect::<Vec<_>>()[..] else {
        return Err(malformed());
    };
    let valid = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    if !matches!(kind, "app" | "runtime") || ![id, arch, branch].into_iter().all(valid) {
        return Err(malformed());
    }
    Ok(Bundle {
        id: id.into(),
        arch: arch.into(),
        branch: branch.into(),
        version: appdata.as_deref().and_then(release_version),
    })
}

/// A variant's GVariant type and its bytes.
struct Variant {
    ty: Vec<u8>,
    bytes: Vec<u8>,
}

/// The key of the `{sv}` entry at `entry`, and for `ref` and `appdata` its
/// value. Other values, such as the delta parts, are not read.
fn entry_value(
    reader: &mut (impl Read + Seek),
    entry: u64,
    len: u64,
) -> Result<(Vec<u8>, Option<Variant>), String> {
    let size = offset_size(len);
    if len <= size {
        return Err(malformed());
    }
    let body = len - size;
    let key_end = offset_at(reader, entry + body, size)?;
    if key_end == 0 || key_end > body {
        return Err(malformed());
    }
    if key_end > MAX_KEY {
        return Ok((vec![], None));
    }
    let mut key = read_at(reader, entry, key_end)?;
    if key.pop() != Some(0) {
        return Err(malformed());
    }
    let limit = match key.as_slice() {
        b"ref" => MAX_REF,
        b"appdata" => MAX_APPDATA,
        _ => return Ok((key, None)),
    };
    let value = align8(key_end);
    if value > body || body - value > limit + 16 {
        return Ok((key, None));
    }
    // A variant is its value, a zero byte, then its type.
    let mut variant = read_at(reader, entry + value, body - value)?;
    let Some(separator) = variant.iter().rposition(|b| *b == 0) else {
        return Err(malformed());
    };
    let ty = variant.split_off(separator + 1);
    variant.pop();
    Ok((key, Some(Variant { ty, bytes: variant })))
}

/// The version of the first `<release>` in gzipped AppStream XML, which
/// lists the newest first.
fn release_version(gzipped: &[u8]) -> Option<String> {
    let mut xml = String::new();
    flate2::read::GzDecoder::new(gzipped)
        .take(MAX_APPDATA_XML)
        .read_to_string(&mut xml)
        .ok()?;
    first_release(&xml)
}

/// The newest release of the component `id` in a catalog of many, such as
/// a Flatpak remote's AppStream data.
pub(crate) fn component_release(xml: &str, id: &str) -> Option<String> {
    let (plain, desktop) = (format!("<id>{id}</id>"), format!("<id>{id}.desktop</id>"));
    xml.split("<component")
        .skip(1)
        .map(|component| component.split("</component>").next().unwrap_or_default())
        .find(|component| component.contains(&plain) || component.contains(&desktop))
        .and_then(first_release)
}

/// The version of the first `<release>` in AppStream XML.
fn first_release(xml: &str) -> Option<String> {
    let rest = xml
        .match_indices("<release")
        .map(|(at, prefix)| &xml[at + prefix.len()..])
        .find(|rest| rest.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/'))?;
    let tag = &rest[..rest.find('>')?];
    let mut words = tag;
    while let Some(at) = words.find("version") {
        let before = &words[..at];
        words = &words[at + "version".len()..];
        if !before.ends_with(char::is_whitespace) {
            continue;
        }
        let value = words.trim_start().strip_prefix('=')?.trim_start();
        let quote = value.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let value = &value[1..];
        let version = &value[..value.find(quote)?];
        return (!version.is_empty()
            && version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".+-_~:".contains(&b)))
        .then(|| version.to_owned());
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    /// `body` followed by framing offsets that make it `offsets.len()`
    /// offsets long, each as wide as the whole container needs.
    fn framed(body: &[u8], offsets: &[u64]) -> Vec<u8> {
        let size = [1, 2, 4, 8]
            .into_iter()
            .find(|size| offset_size(body.len() as u64 + size * offsets.len() as u64) == *size)
            .unwrap();
        let mut out = body.to_vec();
        for offset in offsets {
            out.extend_from_slice(&offset.to_le_bytes()[..size as usize]);
        }
        out
    }

    fn pad(bytes: &mut Vec<u8>) {
        while !bytes.len().is_multiple_of(8) {
            bytes.push(0);
        }
    }

    fn entry(key: &str, ty: &str, value: &[u8]) -> Vec<u8> {
        let mut body = format!("{key}\0").into_bytes();
        let key_end = body.len() as u64;
        pad(&mut body);
        body.extend_from_slice(value);
        body.push(0);
        body.extend_from_slice(ty.as_bytes());
        framed(&body, &[key_end])
    }

    pub(crate) fn gzip(text: &str) -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(text.as_bytes()).unwrap();
        encoder.finish().unwrap()
    }

    /// A bundle with these header entries, shaped like `flatpak
    /// build-bundle` writes them, and `tail` standing in for the rest.
    pub(crate) fn bundle(entries: &[(&str, &str, Vec<u8>)], tail: usize) -> Vec<u8> {
        let entries: Vec<_> = entries
            .iter()
            .map(|(key, ty, value)| entry(key, ty, value))
            .collect();
        framed_bundle(&entries, tail)
    }

    /// A bundle of already framed `{sv}` entries.
    fn framed_bundle(entries: &[Vec<u8>], tail: usize) -> Vec<u8> {
        let mut dict = Vec::new();
        let mut ends = Vec::new();
        for entry in entries {
            pad(&mut dict);
            dict.extend(entry);
            ends.push(dict.len() as u64);
        }
        let dict = framed(&dict, &ends);
        let mut body = dict.clone();
        body.extend(std::iter::repeat_n(b'x', tail));
        // The other members' offsets come first, the dictionary's last.
        let mut offsets = vec![body.len() as u64; 5];
        offsets.push(dict.len() as u64);
        framed(&body, &offsets)
    }

    pub(crate) fn app(reference: &str, version: Option<&str>) -> Vec<u8> {
        let mut entries = vec![
            ("flatpak", "u", 1u32.to_le_bytes().to_vec()),
            ("ref", "s", format!("{reference}\0").into_bytes()),
            (
                "metadata",
                "s",
                b"[Application]\nname=org.example.Synthetic\n\0".to_vec(),
            ),
        ];
        if let Some(version) = version {
            let xml = format!(
                "<component><releases>\n<release type=\"stable\" version=\"{version}\" \
                 timestamp=\"1\"/>\n<release version=\"0.1\"/></releases></component>"
            );
            entries.push(("appdata", "ay", gzip(&xml)));
        }
        entries.push(("deltas/part/0", "(yay)", vec![b'd'; 300]));
        bundle(&entries, 70_000)
    }

    fn parse(bytes: &[u8]) -> Result<Bundle, String> {
        read_from(&mut Cursor::new(bytes), bytes.len() as u64)
    }

    #[test]
    fn a_bundle_names_its_app_and_newest_release() {
        let bytes = app("app/org.example.Synthetic/x86_64/stable", Some("2.1.0"));
        assert_eq!(
            parse(&bytes),
            Ok(Bundle {
                id: "org.example.Synthetic".into(),
                arch: "x86_64".into(),
                branch: "stable".into(),
                version: Some("2.1.0".into()),
            })
        );
        let runtime = parse(&app("runtime/org.example.Platform/aarch64/24.08", None)).unwrap();
        assert_eq!(
            (
                runtime.id.as_str(),
                runtime.branch.as_str(),
                runtime.version
            ),
            ("org.example.Platform", "24.08", None)
        );
        // Small bundles frame with narrower offsets.
        let small = bundle(
            &[(
                "ref",
                "s",
                b"app/org.example.Small/x86_64/master\0".to_vec(),
            )],
            0,
        );
        assert_eq!(parse(&small).unwrap().id, "org.example.Small");
        // The bundle other crates' tests download.
        let fixture = parse(include_bytes!("backends/fixtures/synthetic.flatpak")).unwrap();
        assert_eq!(
            (fixture.id.as_str(), fixture.version.as_deref()),
            ("org.example.Synthetic", Some("1.0"))
        );
    }

    #[test]
    fn a_bundle_read_from_disk_matches() {
        let path = std::env::temp_dir().join(format!(
            "pkgdeck-flatpak-bundle-{}.flatpak",
            std::process::id()
        ));
        std::fs::write(&path, app("app/org.example.Disk/x86_64/stable", Some("1"))).unwrap();
        let bundle = read(&path);
        std::fs::write(&path, b"not a bundle").expect("write an unreadable bundle");
        let rejected = read(&path);
        std::fs::remove_file(&path).expect("remove the private bundle fixture");
        assert_eq!(bundle.unwrap().id, "org.example.Disk");
        assert_eq!(rejected, Err("not a Flatpak bundle".into()));
        assert!(read(Path::new("/nonexistent/pkgdeck.flatpak")).is_err());
    }

    #[test]
    fn offsets_widen_with_the_container() {
        for (len, size) in [
            (0, 0),
            (1, 1),
            (0xff, 1),
            (0x100, 2),
            (0xffff, 2),
            (0x1_0000, 4),
            (0xffff_ffff, 4),
            (0x1_0000_0000, 8),
            (u64::MAX, 8),
        ] {
            assert_eq!(offset_size(len), size, "{len:#x}");
        }
    }

    #[test]
    fn releases_are_read_only_from_a_release_version() {
        for (xml, expected) in [
            (r#"<releases><release version="3" /></releases>"#, Some("3")),
            (r"<release  version = '4.0~rc1'>", Some("4.0~rc1")),
            (r#"<release timestamp="1" version="5"/>"#, Some("5")),
            (r#"<release unversion="1" version="6"/>"#, Some("6")),
            (r#"<releases></releases>"#, None),
            (r#"<release></release><release version="older"/>"#, None),
            (r#"<release/><release version="older"/>"#, None),
            (r#"<release date="2024"/>"#, None),
            (r#"<release version=""/>"#, None),
            (r#"<release version="1 2"/>"#, None),
            (r#"<release version="<x>"/>"#, None),
            (r#"<release version=7/>"#, None),
            (r#"<release version="8"#, None),
            ("<release", None),
            (r#"é<release version="9"/>"#, Some("9")),
            (
                r#"<release_name version="1"/><release version="2"/>"#,
                Some("2"),
            ),
            (r#"<release version="3" <release version="4">"#, Some("3")),
        ] {
            assert_eq!(release_version(&gzip(xml)).as_deref(), expected, "{xml}");
        }
        assert_eq!(release_version(b"not gzip"), None);
        // In a remote's catalog, only the named app's own releases count.
        let catalog = r#"<components version="0.8"><component><id>org.example.Other</id><releases><release version="9"/></releases></component>
            <component><id>org.example.App.desktop</id><releases><release version="2.0"/><release version="1.0"/></releases></component>
            <component><id>org.example.Plain</id><releases><release version="3"/></releases></component>
            <component><id>org.example.Bare</id></component><component><id>org.example.Next</id><releases><release version="4"/></releases></component></components>"#;
        for (id, expected) in [
            ("org.example.App", Some("2.0")),
            ("org.example.Plain", Some("3")),
            ("org.example.Bare", None),
            ("org.example", None),
            ("org.example.Missing", None),
        ] {
            assert_eq!(component_release(catalog, id).as_deref(), expected, "{id}");
        }
    }

    #[test]
    fn broken_or_foreign_files_are_refused() {
        for reference in [
            "app/org.example.App/x86_64",
            "app/org.example.App/x86_64/stable/extra",
            "extension/org.example.App/x86_64/stable",
            "app//x86_64/stable",
            "app/org.example App/x86_64/stable",
        ] {
            assert!(parse(&app(reference, None)).is_err(), "{reference}");
        }
        // No ref, or a ref of the wrong type.
        assert!(parse(&bundle(&[("flatpak", "u", vec![1, 0, 0, 0])], 0)).is_err());
        assert!(parse(&bundle(&[("ref", "ay", b"app/a/b/c".to_vec())], 0)).is_err());
        let unterminated = bundle(&[("ref", "s", b"app/a/b/c".to_vec())], 0);
        assert!(parse(&unterminated).is_err());
        // A ref too long to be one is not read.
        let long = format!("app/{}/x86_64/stable\0", "a".repeat(2000));
        assert!(parse(&bundle(&[("ref", "s", long.into_bytes())], 0)).is_err());
        // A value with no zero byte before its type.
        let mut body = b"ref\0".to_vec();
        pad(&mut body);
        body.extend_from_slice(b"app/a/b/cs");
        let untyped = framed_bundle(&[framed(&body, &[4])], 0);
        assert!(parse(&untyped).is_err());
        for bytes in [&b""[..], b"x", b"\x00", b"flatpak\x00\x01"] {
            assert!(parse(bytes).is_err());
        }
    }

    /// Every truncation and single-byte change of a bundle either reads or
    /// fails; none panics or reads past the end.
    #[test]
    fn damaged_bundles_never_panic() {
        let bytes = app("app/org.example.Synthetic/x86_64/stable", Some("2"));
        let header = bytes.len() - 70_000;
        let mut cases = 0;
        for len in (0..bytes.len()).step_by(97).chain(header - 64..header + 64) {
            let _ = parse(&bytes[..len.min(bytes.len())]);
            cases += 1;
        }
        let interesting = (0..header).chain(bytes.len() - 16..bytes.len());
        for at in interesting {
            for value in [0x00, 0x01, 0x7f, 0xff] {
                let mut damaged = bytes.clone();
                damaged[at] = value;
                let _ = parse(&damaged);
                cases += 1;
            }
        }
        assert!(cases > 1000);
    }

    #[test]
    fn bundles_at_the_dictionary_limit_keep_their_identity() {
        let mut entries = (0..4095)
            .map(|number| entry(&format!("delta-{number}"), "ay", b"ignored"))
            .collect::<Vec<_>>();
        entries.push(entry("ref", "s", b"app/org.example.Limit/x86_64/stable\0"));
        assert_eq!(
            parse(&framed_bundle(&entries, 0))
                .expect("read a full dictionary")
                .id,
            "org.example.Limit"
        );
        entries.push(entry("extra-delta", "ay", b"ignored"));
        assert_eq!(parse(&framed_bundle(&entries, 0)), Err(malformed()));
    }

    #[test]
    fn long_opaque_keys_do_not_hide_the_app_in_the_next_entry() {
        let reference = entry("ref", "s", b"app/org.example.Limit/x86_64/stable\0");
        // A key that fits must have its NUL separator. Larger opaque
        // entries are skipped without reading their key or value.
        for (key_bytes, accepted) in [(255, false), (256, true)] {
            let mut opaque = entry(&"k".repeat(key_bytes), "ay", b"ignored");
            opaque[key_bytes] = b'k';
            let parsed = parse(&framed_bundle(&[opaque, reference.clone()], 0));
            if accepted {
                assert_eq!(
                    parsed.expect("skip the opaque entry").id,
                    "org.example.Limit"
                );
            } else {
                assert_eq!(parsed, Err(malformed()));
            }
        }
    }

    #[test]
    fn an_app_keeps_its_identity_when_its_appdata_exceeds_either_limit() {
        let reference = entry("ref", "s", b"runtime/org.example.Limit/aarch64/24.08\0");
        let release = r#"<release version="2.1"/>"#;
        let gzip_with_length = |length| {
            let mut data = gzip(release);
            data.resize(length, 0);
            data
        };
        let read_version = |data: &[u8]| {
            let appdata = entry("appdata", "ay", data);
            let bundle = parse(&framed_bundle(&[reference.clone(), appdata], 0))
                .expect("read the runtime identity");
            assert_eq!(bundle.id, "org.example.Limit");
            bundle.version
        };
        assert_eq!(
            read_version(&gzip_with_length(4_194_304)).as_deref(),
            Some("2.1")
        );
        // The framed bytes include the separator and the two-byte type.
        // This payload uses exactly the available space including those bytes.
        assert_eq!(
            read_version(&gzip_with_length(4_194_317)).as_deref(),
            Some("2.1")
        );
        assert_eq!(read_version(&gzip_with_length(4_194_318)), None);
        assert_eq!(read_version(&gzip_with_length(4_194_368)), None);

        let mut xml = " ".repeat(16_777_216 - release.len());
        xml.push_str(release);
        assert_eq!(read_version(&gzip(&xml)).as_deref(), Some("2.1"));
        xml.insert(0, ' ');
        assert_eq!(read_version(&gzip(&xml)), None);
    }

    #[test]
    fn a_bundle_shorter_than_its_stated_size_is_malformed() {
        let mut short = Cursor::new(vec![0_u8; 4]);
        assert_eq!(read_from(&mut short, 100).err(), Some(malformed()));
    }

    #[test]
    fn framing_offsets_stay_little_endian_at_each_width() {
        for (bytes, expected) in [
            (&b""[..], 0),
            (&b"\xff"[..], 0xff),
            (&b"\x12\x34"[..], 0x3412),
            (&b"\x12\x34\x56\x78"[..], 0x7856_3412),
            (
                &b"\x12\x34\x56\x78\x90\xab\xcd\xef"[..],
                0xefcd_ab90_7856_3412,
            ),
            (
                &b"\x12\x34\x56\x78\x90\xab\xcd\xef\x42"[..],
                0xefcd_ab90_7856_3412,
            ),
        ] {
            assert_eq!(
                offset_at(&mut Cursor::new(bytes), 0, bytes.len() as u64),
                Ok(expected)
            );
        }
    }

    struct TraceReader {
        input: Cursor<Vec<u8>>,
        seeks: Vec<SeekFrom>,
    }
    impl TraceReader {
        fn new(input: Vec<u8>) -> Self {
            Self {
                input: Cursor::new(input),
                seeks: Vec::new(),
            }
        }
    }
    impl Read for TraceReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.input.read(buf)
        }
    }
    impl Seek for TraceReader {
        fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
            self.seeks.push(position);
            self.input.seek(position)
        }
    }

    #[test]
    fn the_dictionary_may_end_at_its_frame_but_not_past_it() {
        let reference = entry("ref", "s", b"app/org.example.AtFrame/aarch64/stable\0");
        let dict = framed(&reference, &[reference.len() as u64]);
        let header_only = framed(&dict, &[dict.len() as u64]);
        assert_eq!(
            parse(&header_only)
                .expect("read a dictionary up to its frame")
                .id,
            "org.example.AtFrame"
        );
        for end in [1, 6] {
            let mut reader = TraceReader::new(vec![0, 0, 0, 0, 0, end]);
            let reason = read_from(&mut reader, 6).expect_err("reject the invalid dictionary");
            assert!(!reason.is_empty(), "the file-open error needs a reason");
            assert_eq!(reader.seeks, [SeekFrom::Start(5)], "dictionary end {end}");
        }
    }

    #[test]
    fn extra_payload_does_not_need_to_end_at_a_four_byte_boundary() {
        let reference = entry("ref", "s", b"app/org.example.OddTable/aarch64/stable\0");
        for size in [65_539, 65_540, 65_541, 65_542] {
            let opaque = entry("delta", "ay", &vec![b'x'; size]);
            let parsed = parse(&framed_bundle(&[reference.clone(), opaque], 0))
                .expect("the opaque entry can end at any offset");
            assert_eq!(parsed.id, "org.example.OddTable");
        }
    }

    #[test]
    fn an_opaque_key_can_fill_the_entry_without_reading_outside_it() {
        let reference = entry("ref", "s", b"app/org.example.KeyEdge/aarch64/stable\0");
        let opaque = framed(b"tag\0", &[4]);
        let actual = parse(&framed_bundle(&[opaque, reference], 0))
            .expect("an opaque entry does not need a value");
        assert_eq!(actual.id, "org.example.KeyEdge");
        for end in [0, 5] {
            let mut reader = TraceReader::new(vec![b't', b'a', b'g', 0, end]);
            assert!(entry_value(&mut reader, 0, 5).is_err());
            assert_eq!(reader.seeks, [SeekFrom::Start(4)], "opaque key end {end}");
        }
    }

    #[test]
    fn an_empty_entry_cannot_read_from_the_offset_table() {
        let opaque = framed(b"tag\0", &[4]);
        let bytes = framed_bundle(&[opaque, Vec::new()], 0);
        let len = bytes.len() as u64;
        let mut reader = TraceReader::new(bytes);
        assert_eq!(
            read_from(&mut reader, len),
            Err("not a Flatpak bundle".into())
        );
        assert_eq!(reader.seeks, [15, 9, 8, 4, 0].map(SeekFrom::Start));
    }

    #[test]
    fn a_known_key_with_no_value_space_is_distinct_from_an_empty_variant() {
        let reference = entry("ref", "s", b"app/org.example.FrameValue/aarch64/stable\0");
        // With no room for alignment, the key is readable but there is
        // no value. The following valid reference still names the app.
        let unpadded = framed(b"ref\0", &[4]);
        assert_eq!(
            parse(&framed_bundle(&[unpadded, reference.clone()], 0))
                .expect("skip the value that does not fit")
                .id,
            "org.example.FrameValue"
        );
        // Alignment fits exactly, but leaves an empty variant with no
        // separator or type. It is malformed, not an absent value.
        let empty = framed(b"ref\0\0\0\0\0", &[4]);
        let error =
            parse(&framed_bundle(&[empty, reference], 0)).expect_err("reject the empty variant");
        assert_eq!(error, malformed());
    }
}
