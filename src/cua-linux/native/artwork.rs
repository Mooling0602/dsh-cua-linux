//! Presentation-only metadata. Never use a title, icon or wrapper heuristic for authorization.
use crate::apps::{data_dirs, executable, locale};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{DynamicImage, ImageFormat, ImageReader, Rgba, RgbaImage};
use std::{
    env, fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn store_root(path: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix("/nix/store").ok()?;
    let std::path::Component::Normal(root) = rest.components().next()? else {
        return None;
    };
    Some(Path::new("/nix/store").join(root))
}

fn shares(path: &Path) -> Vec<PathBuf> {
    let mut dirs = data_dirs();
    if let Some(root) = store_root(path) {
        dirs.insert(0, root.join("share"));
    }
    if let Some(home) = env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/flatpak/exports/share"));
    }
    dirs.push("/var/lib/flatpak/exports/share".into());
    dirs
}

fn unwrapped(name: &str) -> &str {
    let raw = name.strip_prefix('.').unwrap_or(name);
    raw.strip_suffix("-wrapped").unwrap_or(raw)
}

fn matches_path(target: &Path, candidate: &Path) -> bool {
    let source = target.canonicalize().unwrap_or_else(|_| target.into());
    let dest = candidate
        .canonicalize()
        .unwrap_or_else(|_| candidate.into());
    if source == dest {
        return true;
    }
    let Some(root) = store_root(&source) else {
        return false;
    };
    if store_root(&dest).as_ref() != Some(&root) {
        return false;
    }
    let basename = |p: &Path| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase()
    };
    let (a, b) = (basename(&source), basename(&dest));
    !a.is_empty() && !b.is_empty() && (a.contains(&b) || b.contains(&a))
}

fn matches_command(target: &Path, cmd: &str) -> bool {
    let Some(tokens) = shlex::split(cmd) else {
        return false;
    };
    let Some(program) = tokens.first() else {
        return false;
    };
    if program.starts_with('/') {
        return matches_path(target, Path::new(program));
    }
    if program.contains('/')
        || target.file_name().and_then(|s| s.to_str()).map(unwrapped) != Some(program.as_str())
    {
        return false;
    }
    let Some(parent) = target.parent() else {
        return false;
    };
    executable(program)
        .into_iter()
        .chain([parent.join(program), parent.join("bin").join(program)])
        .any(|p| p.is_file() && matches_path(target, &p))
}

#[derive(Default)]
pub struct Metadata {
    pub name: String,
    pub icon: String,
}

fn metadata_in(app_id: &str, exe: &Path, dirs: &[PathBuf]) -> Metadata {
    let lang = locale();
    let short = lang.split('_').next().unwrap_or_default();
    let mut fallback = None;
    for share in dirs {
        let mut files: Vec<_> = fs::read_dir(share.join("applications"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|f| f.path())
            .filter(|f| f.extension().is_some_and(|x| x == "desktop"))
            .collect();
        files.sort();
        for path in files {
            if !path
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= 262144)
            {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let fields = crate::apps::fields(&text);
            let get = |k: &str| fields.get(k).copied().unwrap_or_default();
            let by_id = !app_id.is_empty()
                && (path
                    .file_stem()
                    .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(app_id))
                    || get("StartupWMClass").eq_ignore_ascii_case(app_id));
            if !by_id
                && (fallback.is_some()
                    || !exe.is_absolute()
                    || !["TryExec", "Exec"]
                        .iter()
                        .any(|k| matches_command(exe, get(k))))
            {
                continue;
            }
            let name = [
                get(&format!("Name[{lang}]")),
                get(&format!("Name[{short}]")),
                get("Name"),
            ]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or_default();
            let item = Metadata {
                name: name.into(),
                icon: get("Icon").into(),
            };
            if by_id || app_id.is_empty() {
                return item;
            }
            fallback = Some(item);
        }
    }
    fallback.unwrap_or_default()
}

pub fn metadata(app_id: &str, exe: &Path) -> Metadata {
    metadata_in(app_id, exe, &shares(exe))
}

fn safe(name: &str) -> bool {
    (1..=127).contains(&name.len())
        && !name.starts_with(['.', '-'])
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_+.-".contains(&c))
}

fn encode(image: DynamicImage) -> Option<String> {
    let mut bytes = Cursor::new(Vec::new());
    image
        .thumbnail(64, 64)
        .write_to(&mut bytes, ImageFormat::Png)
        .ok()?;
    Some(format!(
        "data:image/png;base64,{}",
        STANDARD.encode(bytes.into_inner())
    ))
}

fn png(bytes: Vec<u8>) -> Option<String> {
    let (w, h) = ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png)
        .into_dimensions()
        .ok()?;
    if w.max(h) > 1024 {
        return None;
    }
    encode(image::load_from_memory_with_format(&bytes, ImageFormat::Png).ok()?)
}

fn render_svg(bytes: Vec<u8>) -> Option<Vec<u8>> {
    let tool = env::var_os("DSH_CUA_RSVG_CONVERT")?;
    if !Path::new(&tool).is_absolute() {
        return None;
    }
    // No file URI: an SVG must not resolve neighbouring files.
    let mut child = Command::new(tool)
        .args(["-a", "-w", "64", "-h", "64"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut input = child.stdin.take()?;
    let output = child.stdout.take()?;
    let writer = std::thread::spawn(move || input.write_all(&bytes));
    let reader = std::thread::spawn(move || {
        let mut data = vec![];
        output.take(65537).read_to_end(&mut data).map(|_| data)
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if start.elapsed() < Duration::from_secs(2) => {
                std::thread::sleep(Duration::from_millis(5))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    writer.join().ok()?.ok()?;
    reader.join().ok()?.ok().filter(|d| d.len() <= 65536)
}

fn load(path: &Path) -> Option<String> {
    if !path
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 1048576)
    {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    if path.extension()?.to_str()? == "svg" {
        png(render_svg(bytes)?)
    } else {
        png(bytes)
    }
}

fn load_icon_names(names: impl IntoIterator<Item = String>, dirs: &[PathBuf]) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    for name in names
        .into_iter()
        .filter(|name| safe(name) && seen.insert(name.clone()))
    {
        for dir in dirs {
            let root = dir.join("icons/hicolor");
            for size in [64, 48, 96, 128, 32, 256, 512, 24, 16] {
                if let Some(icon) = load(&root.join(format!("{size}x{size}/apps/{name}.png"))) {
                    return Some(icon);
                }
            }
            if let Some(icon) = load(&root.join(format!("scalable/apps/{name}.svg")))
                .or_else(|| load(&dir.join(format!("pixmaps/{name}.png"))))
            {
                return Some(icon);
            }
        }
    }
    None
}

fn preferred_icon_name(icon: &str) -> &str {
    [".svg", ".png", ".xpm"]
        .iter()
        .find_map(|suffix| icon.strip_suffix(suffix))
        .unwrap_or(icon)
}

fn generic_icon() -> String {
    let fallback = RgbaImage::from_fn(64, 64, |x, y| {
        Rgba(match (x, y) {
            (8..=55, 20..=51) => [226, 232, 240, 255],
            (10..=13 | 17..=20 | 24..=27, 12..=15) => [255; 4],
            (3..=60, 7..=56) => [100, 116, 139, 255],
            _ => [0; 4],
        })
    });
    encode(fallback.into()).expect("64px generic PNG always encodes")
}

pub fn icon(path: &Path) -> Option<String> {
    if !path.is_absolute() || executable(path.to_str()?).is_none() {
        return None;
    }
    let raw = unwrapped(path.file_name()?.to_str()?);
    let base = raw
        .strip_suffix("-stable")
        .or_else(|| raw.strip_suffix("-bin"))
        .unwrap_or(raw);
    let info = metadata("", path);
    let preferred = preferred_icon_name(&info.icon);
    let mut names = vec![preferred.to_owned(), base.to_owned(), raw.to_owned()];
    if base == "chrome" || base == "chromium" {
        names.extend(["google-chrome", "chromium", "chromium-browser"].map(str::to_owned));
    }
    let dirs = shares(path);
    load_icon_names(names, &dirs).or_else(|| Some(generic_icon()))
}

/// Presentation artwork for a Current Desktop visual locator. `app_id` is
/// only matched against desktop-entry id or StartupWMClass, never treated as
/// process identity or application authorization.
fn visual_icon_from(app_id: &str, dirs: &[PathBuf]) -> String {
    let id = app_id.trim();
    if !id.is_empty() {
        let info = metadata_in(id, Path::new(""), dirs);
        let preferred = preferred_icon_name(&info.icon).to_owned();
        let names = [preferred, id.to_owned()];
        if let Some(icon) = load_icon_names(names, dirs) {
            return icon;
        }
    }
    generic_icon()
}

pub fn visual_icon(app_id: &str) -> String {
    visual_icon_from(app_id, &shares(Path::new("")))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn temp_dir() -> PathBuf {
        std::env::temp_dir().join(format!(
            "dsh-cua-artwork-test-{}",
            crate::world::nonce().unwrap()
        ))
    }

    #[test]
    fn visual_icon_resolves_desktop_icon_without_a_process_path() {
        let root = temp_dir();
        fs::create_dir_all(root.join("applications")).unwrap();
        fs::create_dir_all(root.join("icons/hicolor/64x64/apps")).unwrap();
        fs::write(
            root.join("applications/org.example.Painter.desktop"),
            "[Desktop Entry]\nType=Application\nName=Painter\nExec=painter\nIcon=org.example.Painter\n",
        )
        .unwrap();
        let mut png_bytes = Cursor::new(Vec::new());
        let mut fixture = RgbaImage::new(64, 64);
        fixture.put_pixel(0, 0, Rgba([12, 34, 56, 255]));
        fixture.write_to(&mut png_bytes, ImageFormat::Png).unwrap();
        fs::write(
            root.join("icons/hicolor/64x64/apps/org.example.Painter.png"),
            png_bytes.into_inner(),
        )
        .unwrap();
        let icon = visual_icon_from("org.example.Painter", std::slice::from_ref(&root));
        assert_ne!(icon, generic_icon());
        assert!(icon.starts_with("data:image/png;base64,"));
        assert_eq!(
            visual_icon_from("unknown-app", std::slice::from_ref(&root)),
            generic_icon()
        );
        assert_eq!(
            visual_icon_from("", std::slice::from_ref(&root)),
            generic_icon()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn wrapper_matches_only_own_package() {
        let target = Path::new("/nix/store/aaa-editor/bin/.editor-wrapped");
        assert!(matches_command(
            target,
            "/nix/store/aaa-editor/bin/editor %U"
        ));
        assert!(!matches_command(target, "/nix/store/bbb-editor/bin/editor"));
        assert!(!matches_command(
            target,
            "other /nix/store/aaa-editor/bin/editor"
        ));
    }
    #[test]
    fn reject_icon_paths_and_oversized_png() {
        for bad in ["/tmp/icon", "..", "../icon", "ab/c", "-flag", ".hidden", ""] {
            assert!(!safe(bad));
        }
        assert!(safe("org.example.Editor+1"));
        let mut bytes = Cursor::new(vec![]);
        RgbaImage::new(1025, 1)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        assert!(png(bytes.into_inner()).is_none());
    }
}
