use crate::world::{digest, Target, Worlds};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub argv: Vec<String>,
    pub icon: Option<String>,
    pub wm_class: Option<String>,
}

pub fn executable(cmd: &str) -> Option<PathBuf> {
    let executable = |p: &PathBuf| {
        p.is_absolute()
            && p.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if cmd.contains('/') {
        return Some(PathBuf::from(cmd)).filter(executable);
    }
    env::split_paths(&env::var_os("PATH")?)
        .map(|p| p.join(cmd))
        .find(executable)
}

pub fn locale() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|k| env::var(k).ok())
        .find(|s| !s.is_empty())
        .unwrap_or_default()
        .split(['.', '@'])
        .next()
        .unwrap_or_default()
        .replace('-', "_")
}

pub(crate) fn fields(text: &str) -> BTreeMap<&str, &str> {
    let mut fields = BTreeMap::new();
    let mut active = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            active = line == "[Desktop Entry]";
            continue;
        }
        if !active || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            fields.entry(k.trim()).or_insert(v.trim());
        }
    }
    fields
}

fn parse(id: String, text: &str, lang: &str) -> Option<Entry> {
    let fields = fields(text);
    if fields.get("Type") != Some(&"Application")
        || ["NoDisplay", "Hidden", "Terminal"]
            .iter()
            .any(|k| fields.get(k) == Some(&"true"))
    {
        return None;
    }
    if let Some(cmd) = fields.get("TryExec") {
        executable(cmd)?;
    }
    let name = [lang, lang.split('_').next()?]
        .iter()
        .find_map(|l| fields.get(format!("Name[{l}]").as_str()))
        .or_else(|| fields.get("Name"))?
        .to_string();
    let mut argv = shlex::split(fields.get("Exec")?)?;
    if name.is_empty() || argv.first()?.starts_with('%') || text.contains('\0') {
        return None;
    }
    argv.retain(|a| !a.starts_with('%'));
    if argv.first()?.is_empty() {
        return None;
    }
    Some(Entry {
        id,
        name,
        argv,
        icon: fields.get("Icon").map(|s| s.to_string()),
        wm_class: fields
            .get("StartupWMClass")
            .filter(|value| !value.is_empty())
            .map(|value| value.to_string()),
    })
}

pub(crate) fn identity_key(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn image_key(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .map(identity_key)
        .unwrap_or_default()
}

/// Names a Wayland compositor may publish as a window's `app_id` for this
/// running accessibility application. Only the process image and matching
/// desktop entries contribute; a window title never establishes ownership.
pub fn window_app_ids(executable: &str, pid: u32, accessibility_name: &str) -> HashSet<String> {
    let mut images = HashSet::new();
    for key in [
        image_key(executable),
        std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .map(|name| identity_key(&name))
            .unwrap_or_default(),
        std::fs::read(format!("/proc/{pid}/cmdline"))
            .ok()
            .and_then(|bytes| {
                bytes
                    .split(|byte| *byte == 0)
                    .next()
                    .and_then(|arg| std::str::from_utf8(arg).ok())
                    .map(image_key)
            })
            .unwrap_or_default(),
    ] {
        if !key.is_empty() {
            images.insert(key);
        }
    }
    let mut aliases = images.clone();
    let accessibility = identity_key(accessibility_name);
    let mut available = entries();
    available.extend(nearby_entries(executable));
    let mut name_counts = std::collections::HashMap::new();
    for entry in &available {
        *name_counts
            .entry(identity_key(&entry.name))
            .or_insert(0usize) += 1;
    }
    for entry in available {
        let command_matches = entry
            .argv
            .first()
            .map(|program| images.contains(&image_key(program)))
            .unwrap_or(false);
        let entry_name = identity_key(&entry.name);
        let name_matches = !accessibility.is_empty()
            && entry_name == accessibility
            && name_counts[&entry_name] == 1;
        if !command_matches && !name_matches {
            continue;
        }
        aliases.insert(identity_key(&entry.id));
        if let Some(class) = &entry.wm_class {
            aliases.insert(identity_key(class));
        }
        if let Some(first) = entry.argv.first() {
            aliases.insert(image_key(first));
        }
    }
    aliases.remove("");
    aliases
}

pub fn data_dirs() -> Vec<PathBuf> {
    let home = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")));
    let dirs = env::var_os("XDG_DATA_DIRS")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    home.into_iter()
        .chain(env::split_paths(&dirs))
        .filter(|p| p.is_absolute())
        .collect()
}

fn collect(dir: &Path, paths: &mut Vec<PathBuf>, depth: u8) {
    if depth == 0 {
        return;
    }
    for item in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = item.path();
        if item.file_type().is_ok_and(|t| t.is_dir()) {
            collect(&path, paths, depth - 1);
        } else if path.extension().is_some_and(|e| e == "desktop")
            && path
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= 1024 * 1024)
        {
            paths.push(path);
        }
    }
}

pub fn entries() -> Vec<Entry> {
    let mut seen = HashSet::new();
    let mut result = vec![];
    let lang = locale();
    for root in data_dirs() {
        let mut paths = vec![];
        collect(&root.join("applications"), &mut paths, 12);
        paths.sort();
        for path in paths {
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if !seen.insert(id.to_owned()) {
                continue;
            }
            if let Some(entry) = fs::read_to_string(&path)
                .ok()
                .and_then(|text| parse(id.to_owned(), &text, &lang))
            {
                result.push(entry);
            }
        }
    }
    result
}

fn nearby_entries(executable: &str) -> Vec<Entry> {
    let Some(parent) = Path::new(executable).parent() else {
        return vec![];
    };
    let lang = locale();
    let mut seen = HashSet::new();
    let mut result = vec![];
    for ancestor in parent.ancestors().take(3) {
        let mut paths = vec![];
        collect(&ancestor.join("share/applications"), &mut paths, 2);
        paths.sort();
        for path in paths {
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if !seen.insert(id.to_owned()) {
                continue;
            }
            if let Some(entry) = fs::read_to_string(&path)
                .ok()
                .and_then(|text| parse(id.to_owned(), &text, &lang))
            {
                result.push(entry);
            }
        }
    }
    result
}

pub fn label(name: &str, private: bool, visual: bool) -> String {
    let zh = locale().starts_with("zh");
    let screen = match (private, zh) {
        (true, true) => "虚拟屏",
        (false, true) => "当前桌面",
        (true, false) => "Virtual Screen",
        (false, false) => "Current Desktop",
    };
    let mode = if !visual {
        ""
    } else if zh {
        "·视觉"
    } else {
        " · Visual"
    };
    if name.chars().any(|c| matches!(c, '\u{3400}'..='\u{9fff}')) {
        format!("{name}（{screen}{mode}）")
    } else {
        format!("{name} ({screen}{mode})")
    }
}

pub type Failure = (&'static str, &'static str);
pub fn discover<S, F>(
    worlds: &mut Worlds<crate::atspi::Bus, S, F>,
    session: Option<&crate::session::Session>,
    method: &str,
    params: &Value,
    check: &dyn Fn() -> Result<(), Failure>,
) -> Result<Value, Failure> {
    let query = params["query"].as_str().unwrap_or_default().to_lowercase();
    if !query.is_empty() && query.trim().is_empty() {
        return Err(("INVALID_QUERY", "Enter a non-blank application query"));
    }
    use crate::{atspi, world::WorldId};
    let mut running = atspi::running(&mut worlds.current, check)?;
    running.extend(atspi::running(&mut worlds.virtual_screen, check)?);
    if let Some(session) = session {
        use crate::visual::Source;
        let rows = session.windows(check)?;
        crate::visual::merge(
            &mut running,
            WorldId::VirtualScreen,
            worlds.virtual_screen.bus(),
            &rows,
            check,
        )?;
    }
    check()?;
    let entries = entries();
    if method != "getApp" {
        let mut rows:Vec<_>=running.iter().filter(|r|r.name.to_lowercase().contains(&query)).map(|r|{
            let name=r.display();
            let identity=matches!(r.target,Target::Atspi{..}).then_some(&r.id);
            json!({"id":r.id,"identity":identity,"name":name,"displayName":name,"pid":r.pid,"isRunning":true})
        }).collect();
        rows.extend(entries
            .iter()
            .filter(|e|!running.iter().any(|r|r.world==WorldId::VirtualScreen && r.name.to_lowercase()==e.name.to_lowercase()))
            .filter(|e| e.name.to_lowercase().contains(&query))
            .map(|e| {
                let name = label(&e.name, true, false);
                json!({"id":e.id,"name":name,"displayName":name,"identity":null,"isRunning":false})
            })
            );
        if !query.is_empty()
            && params["maxAppMatches"]
                .as_u64()
                .is_some_and(|n| rows.len() as u64 > n)
        {
            return Err(("TOO_MANY_MATCHES", "Use a more specific application query"));
        }
        return Ok(Value::Array(rows));
    }
    let selector = params["selector"].as_str().unwrap_or_default();
    let mut matched = running.into_iter().filter(|r| r.selected(selector));
    if let Some(r) = matched.next() {
        if matched.next().is_some() {
            return Err(("AMBIGUOUS_APP", "Select one application by id"));
        }
        let world = match r.world {
            WorldId::CurrentDesktop => &mut worlds.current,
            WorldId::VirtualScreen => &mut worlds.virtual_screen,
        };
        let name = r.display();
        check()?;
        let handle = world
            .select(r.target, name.clone(), &r.id)
            .map_err(|_| ("APP_ACCESS_REQUIRED", "Cannot allocate handle"))?;
        let (_, app) = world
            .resolve(&handle)
            .ok_or(("APP_ACCESS_REQUIRED", "Application expired"))?;
        return Ok(selection(
            &handle,
            &name,
            true,
            &app.authorization,
            Path::new(&r.exe),
        ));
    }
    let mut candidates = entries.into_iter().filter(|e| {
        selector == e.id
            || selector == e.name
            || selector == format!("{}.desktop", e.id)
            || selector == label(&e.name, true, false)
    });
    let e = candidates
        .next()
        .ok_or(("APP_NOT_FOUND", "Select an application by id"))?;
    if candidates.next().is_some() {
        return Err(("AMBIGUOUS_APP", "Select one application by id"));
    }
    let name = label(&e.name, true, false);
    let path = executable(&e.argv[0]).unwrap_or_else(|| PathBuf::from(&e.argv[0]));
    let id = digest(&["pending", &e.id, &e.argv.join("\0")]);
    let world = &mut worlds.virtual_screen;
    let handle = world
        .select(
            Target::Pending {
                entry: e.id,
                argv: e.argv,
            },
            name.clone(),
            &id,
        )
        .map_err(|_| ("APP_ACCESS_REQUIRED", "Cannot allocate handle"))?;
    let (_, app) = world
        .resolve(&handle)
        .ok_or(("APP_ACCESS_REQUIRED", "Application expired"))?;
    Ok(selection(&handle, &name, false, &app.authorization, &path))
}

pub fn selection(handle: &str, name: &str, running: bool, id: &str, path: &Path) -> Value {
    let mut result = json!({"appHandle":handle,"name":name,"running":running,"authorization":{"id":id,"name":name,"executablePath":path,"persistable":false}});
    if let Some(icon) = crate::artwork::icon(path) {
        result["applicationIcon"] = Value::String(icon);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ignores_action_groups_and_handles_quoted_arguments() {
        let text="[Desktop Entry]\nType=Application\nName=Editor\nName[zh]=编辑器\nExec=editor \"two words\" %F\n[Desktop Action Other]\nExec=other";
        let app = parse("editor".into(), text, "zh_CN").unwrap();
        assert_eq!(app.argv, ["editor", "two words"]);
        assert_eq!(app.name, "编辑器");
        assert_eq!(app.wm_class, None);
        let entry = parse(
            "editor".into(),
            &text.replace("Type=", "StartupWMClass=EditorWindow\nType="),
            "en",
        )
        .unwrap();
        assert_eq!(entry.wm_class.as_deref(), Some("EditorWindow"));
        assert_eq!(identity_key("Editor-Window"), identity_key("editorwindow"));
        for key in ["Hidden", "Terminal", "NoDisplay"] {
            assert!(parse(
                "id".into(),
                &text.replace("Type=", &format!("{key}=true\nType=")),
                "en"
            )
            .is_none());
        }
    }
}
