//! Icons of installed editors and terminals, read from the apps themselves so the UI
//! can show the real icon next to "Open in Cursor" without touching the network.
//!
//! macOS: `Contents/Info.plist` names the icon (`CFBundleIconFile`), which is an `.icns`
//! container in `Contents/Resources`; modern containers hold PNG members, and the one
//! closest to 32 px is returned as a `data:` URL. Linux: the icon theme directories
//! (`hicolor`) and `pixmaps`. Windows: nothing yet, the UI falls back to a glyph
//! (extracting an icon from an `.exe` needs the Win32 resource API).

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;

/// Preferred pixel sizes for a 16 px tile on a 2× display, best first.
const PREFERRED_SIZES: [u32; 7] = [32, 64, 128, 256, 16, 512, 1024];
/// Maximum `.icns` container size read from a macOS app bundle (4 MiB).
const MAX_ICNS_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum icon (PNG/SVG) or `Info.plist` size read from disk (256 KiB).
const MAX_ICON_BYTES: u64 = 256 * 1024;

/// Read `path` up to `max` bytes; returns `None` if the file cannot be opened or is
/// larger than `max`.
fn read_capped(path: &Path, max: u64) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(max + 1).read_to_end(&mut buf).ok()?;
    (buf.len() as u64 <= max).then_some(buf)
}

/// `data:` URL for the icon of a macOS bundle, if one can be read.
#[must_use]
pub fn macos_bundle_icon(bundle: &Path) -> Option<String> {
    let contents = bundle.join("Contents");
    let resources = contents.join("Resources");
    let named = read_capped(&contents.join("Info.plist"), MAX_ICON_BYTES)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|xml| plist_icon_file(&xml))
        .map(|name| {
            let has_ext = Path::new(&name)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("icns"));
            let file = if has_ext {
                name
            } else {
                format!("{name}.icns")
            };
            resources.join(file)
        })
        .filter(|p| p.is_file());
    let path = named.or_else(|| first_icns(&resources))?;
    let bytes = read_capped(&path, MAX_ICNS_BYTES)?;
    icns_png(&bytes).map(png_data_url)
}

/// `data:` URL for the first icon found under the usual Linux theme directories.
#[must_use]
pub fn linux_theme_icon(names: &[&str]) -> Option<String> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME") {
        roots.push(PathBuf::from(dir).join("icons"));
    } else if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(home).join(".local/share/icons"));
    }
    roots.push(PathBuf::from("/usr/share/icons"));
    roots.push(PathBuf::from("/usr/local/share/icons"));
    for name in names {
        for root in &roots {
            for size in ["32x32", "48x48", "64x64", "128x128", "scalable"] {
                let dir = root.join("hicolor").join(size).join("apps");
                if let Some(url) = read_icon(&dir.join(format!("{name}.png")))
                    .or_else(|| read_icon(&dir.join(format!("{name}.svg"))))
                {
                    return Some(url);
                }
            }
        }
        let pixmaps = Path::new("/usr/share/pixmaps");
        if let Some(url) = read_icon(&pixmaps.join(format!("{name}.png")))
            .or_else(|| read_icon(&pixmaps.join(format!("{name}.svg"))))
        {
            return Some(url);
        }
    }
    None
}

fn read_icon(path: &Path) -> Option<String> {
    let bytes = read_capped(path, MAX_ICON_BYTES)?;
    match path.extension().and_then(|e| e.to_str()) {
        Some("png") if bytes.starts_with(PNG_MAGIC) => Some(png_data_url(&bytes)),
        Some("svg") => Some(format!(
            "data:image/svg+xml;base64,{}",
            STANDARD.encode(&bytes)
        )),
        _ => None,
    }
}

fn first_icns(resources: &Path) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(resources)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "icns"))
        .collect();
    found.sort();
    found.into_iter().next()
}

/// Value of `CFBundleIconFile` in an XML property list. Binary plists yield `None`, in
/// which case the caller falls back to the first `.icns` in `Resources`.
fn plist_icon_file(xml: &str) -> Option<String> {
    let key = xml.find("<key>CFBundleIconFile</key>")?;
    let rest = &xml[key..];
    let start = rest.find("<string>")? + "<string>".len();
    let end = rest[start..].find("</string>")? + start;
    let name = rest[start..end].trim();
    (!name.is_empty()).then(|| name.to_string())
}

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The PNG member of an ICNS container closest to 32 px, if any.
#[must_use]
pub fn icns_png(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.len() < 8 || &bytes[..4] != b"icns" {
        return None;
    }
    let mut members: Vec<(u32, &[u8])> = Vec::new();
    let mut pos = 8;
    while pos + 8 <= bytes.len() {
        let kind = &bytes[pos..pos + 4];
        let len = u32::from_be_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        if len < 8 || pos + len > bytes.len() {
            break;
        }
        let data = &bytes[pos + 8..pos + len];
        if let Some(size) = member_size(kind) {
            if data.starts_with(PNG_MAGIC) {
                members.push((size, data));
            }
        }
        pos += len;
    }
    PREFERRED_SIZES
        .iter()
        .find_map(|want| members.iter().find(|(s, _)| s == want))
        .or_else(|| members.first())
        .map(|(_, data)| *data)
}

/// Nominal pixel size of an ICNS member type that may hold PNG data.
fn member_size(kind: &[u8]) -> Option<u32> {
    Some(match kind {
        b"icp4" => 16,
        b"icp5" | b"ic11" => 32,
        b"icp6" | b"ic12" => 64,
        b"ic07" => 128,
        b"ic08" | b"ic13" => 256,
        b"ic09" | b"ic14" => 512,
        b"ic10" => 1024,
        _ => return None,
    })
}

fn png_data_url(bytes: &[u8]) -> String {
    format!("data:image/png;base64,{}", STANDARD.encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(kind: &[u8], body: &[u8]) -> Vec<u8> {
        let mut out = kind.to_vec();
        let len = u32::try_from(body.len() + 8).expect("small");
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    fn icns(members: &[Vec<u8>]) -> Vec<u8> {
        let mut body: Vec<u8> = members.concat();
        let mut out = b"icns".to_vec();
        let len = u32::try_from(body.len() + 8).expect("small");
        out.extend_from_slice(&len.to_be_bytes());
        out.append(&mut body);
        out
    }

    fn png(tag: u8) -> Vec<u8> {
        let mut p = PNG_MAGIC.to_vec();
        p.push(tag);
        p
    }

    #[test]
    fn picks_the_member_closest_to_32px_and_skips_non_png() {
        let file = icns(&[
            member(b"ic07", &png(7)),
            member(b"ic04", b"ARGB....."),
            member(b"ic11", &png(11)),
            member(b"info", b"plist"),
        ]);
        let chosen = icns_png(&file).expect("png member");
        assert_eq!(chosen.last(), Some(&11));

        let only_big = icns(&[member(b"ic10", &png(10))]);
        assert_eq!(icns_png(&only_big).expect("png").last(), Some(&10));
    }

    #[test]
    fn rejects_garbage_and_truncated_containers() {
        assert!(icns_png(b"").is_none());
        assert!(icns_png(b"nope1234").is_none());
        let mut truncated = icns(&[member(b"ic11", &png(1))]);
        truncated.truncate(12);
        assert!(icns_png(&truncated).is_none());
    }

    #[test]
    fn reads_the_icon_name_from_an_xml_plist() {
        let xml = r"<plist><dict><key>CFBundleName</key><string>Cursor</string>
            <key>CFBundleIconFile</key>
            <string> Cursor.icns </string></dict></plist>";
        assert_eq!(plist_icon_file(xml).as_deref(), Some("Cursor.icns"));
        assert!(plist_icon_file("bplist00garbage").is_none());
    }

    #[test]
    fn data_url_has_the_png_prefix() {
        assert!(png_data_url(&png(1)).starts_with("data:image/png;base64,iVBOR"));
    }

    #[test]
    fn read_capped_enforces_size_limit() {
        let dir = std::env::temp_dir().join(format!("ym-app-icon-cap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let small = dir.join("small.bin");
        fs::write(&small, vec![1u8; 64]).unwrap();
        assert_eq!(read_capped(&small, 64).map(|b| b.len()), Some(64));
        assert_eq!(read_capped(&small, 63), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn terminal_app_icon_is_readable_on_this_mac() {
        let bundle = Path::new("/System/Applications/Utilities/Terminal.app");
        if bundle.is_dir() {
            let url = macos_bundle_icon(bundle).expect("Terminal has an icon");
            assert!(url.starts_with("data:image/png;base64,"));
        }
    }
}
