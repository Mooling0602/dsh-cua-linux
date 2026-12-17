use crate::world::{digest, Target, WorldId, Worlds};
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

/// Best-effort presentation/routing aliases for a freshly launched desktop
/// entry. They only match a new compositor window to the approved launch
/// group and never establish process or application identity.
pub fn launch_app_ids(entry: &str, argv0: &str) -> HashSet<String> {
    let mut aliases = HashSet::new();
    fn add_image(aliases: &mut HashSet<String>, value: &str) {
        let Some(raw) = Path::new(value).file_name().and_then(|s| s.to_str()) else {
            return;
        };
        let raw = raw.strip_prefix('.').unwrap_or(raw);
        let base = raw
            .strip_suffix("-wrapped")
            .or_else(|| raw.strip_suffix("-bin"))
            .or_else(|| raw.strip_suffix("-stable"))
            .unwrap_or(raw);
        for name in [raw, base] {
            let key = identity_key(name);
            if !key.is_empty() {
                aliases.insert(key);
            }
        }
    }
    add_image(&mut aliases, argv0);
    let id = entry.strip_suffix(".desktop").unwrap_or(entry);
    let key = identity_key(id);
    if !key.is_empty() {
        aliases.insert(key);
    }
    if let Some(found) = entries().into_iter().find(|row| row.id == id) {
        if let Some(class) = found.wm_class {
            let key = identity_key(&class);
            if !key.is_empty() {
                aliases.insert(key);
            }
        }
        if let Some(program) = found.argv.first() {
            add_image(&mut aliases, program);
        }
    }
    aliases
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

pub type Failure = (&'static str, &'static str);
fn world_key(world: WorldId) -> u8 {
    match world {
        WorldId::CurrentDesktop => 0,
        WorldId::VirtualScreen => 1,
    }
}
fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}
fn same_installed(row: &crate::atspi::Running, entry: &Entry) -> bool {
    executable(&entry.argv[0])
        .is_some_and(|path| canonical(&path) == canonical(Path::new(&row.exe)))
}
fn entry_matches<'a>(entries: &'a [Entry], selector: &str) -> Vec<&'a Entry> {
    entries
        .iter()
        .filter(|e| {
            selector == e.id || selector == e.name || selector == format!("{}.desktop", e.id)
        })
        .collect()
}

/// Select one installed or running application in the explicitly requested
/// environment and with the explicitly requested interaction preference.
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
    let mut atspi_running = atspi::running(&mut worlds.current, check)?;
    atspi_running.extend(atspi::running(&mut worlds.virtual_screen, check)?);
    let mut running = atspi_running.clone();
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
    let desktop_candidates = match crate::current_visual::candidates(check) {
        Ok(rows) => rows,
        Err(_) => {
            check()?;
            Vec::new()
        }
    };
    check()?;
    let entries = entries();
    if method != "getApp" {
        let mut unique: Vec<&atspi::Running> = vec![];
        for row in &running {
            if unique
                .iter()
                .any(|known| known.world == row.world && known.id == row.id)
            {
                continue;
            }
            unique.push(row);
        }
        let mut rows: Vec<_> = unique
            .iter()
            .filter(|r| r.name.to_lowercase().contains(&query))
            .map(|r| {
                json!({"id":r.id,"identity":r.id,"name":r.name,"displayName":r.name,"pid":r.pid,"isRunning":true})
            })
            .collect();
        rows.extend(
            desktop_candidates
                .iter()
                .filter(|candidate| candidate.name.to_lowercase().contains(&query))
                .map(|candidate| {
                    json!({"id":candidate.id,"identity":candidate.id,"name":candidate.name,"displayName":candidate.name,"isRunning":true})
                }),
        );
        if method == "listApps" {
            return Ok(Value::Array(rows));
        }
        rows.extend(
            entries
                .iter()
                .filter(|e| {
                    !running
                        .iter()
                        .any(|r| r.name.to_lowercase() == e.name.to_lowercase() || same_installed(r, e))
                })
                .filter(|e| e.name.to_lowercase().contains(&query))
                .map(|e| {
                    json!({"id":e.id,"identity":null,"name":e.name,"displayName":e.name,"isRunning":false})
                }),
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
    // The Linux plugin layer carries the explicit options through the shared
    // rc.3 selector slot. Direct native clients use the same versioned envelope.
    let payload = params["selector"]
        .as_str()
        .and_then(crate::contract::get_app)
        .ok_or((
            "INVALID_ARGUMENT",
            "getApp requires the Linux mode/interaction envelope; use the cua-linux tools",
        ))?;
    let selector = payload["selector"].as_str().unwrap_or_default();
    let (mode, interaction) = match (payload["mode"].as_str(), payload["interaction"].as_str()) {
        (Some("current"), Some(value)) => (
            WorldId::CurrentDesktop,
            crate::world::Interaction::parse(value)
                .ok_or(("INVALID_ARGUMENT", "interaction must be at-spi or visual"))?,
        ),
        (Some("virtual"), Some(value)) => (
            WorldId::VirtualScreen,
            crate::world::Interaction::parse(value)
                .ok_or(("INVALID_ARGUMENT", "interaction must be at-spi or visual"))?,
        ),
        (Some(_), _) => return Err(("INVALID_ARGUMENT", "mode must be current or virtual")),
        _ => return Err(("INVALID_ARGUMENT", "getApp requires mode and interaction")),
    };
    let installed = entry_matches(&entries, selector);
    if installed.len() > 1 {
        return Err(("AMBIGUOUS_APP", "Select one application by id"));
    }
    let installed = installed.first().copied();
    if mode == WorldId::CurrentDesktop && interaction == crate::world::Interaction::Visual {
        let mut matches: Vec<_> = desktop_candidates
            .iter()
            .filter(|candidate| candidate.selected(selector))
            .collect();
        if matches.len() > 1 {
            return Err((
                "AMBIGUOUS_APP",
                "Multiple current windows match; use an id from this discovery",
            ));
        }
        if let Some(candidate) = matches.pop() {
            let world = &mut worlds.current;
            let name = candidate.name.clone();
            check()?;
            let handle = world
                .select_as(
                    candidate.target(),
                    name.clone(),
                    &candidate.id,
                    crate::world::Interaction::Visual,
                )
                .map_err(|_| ("APP_ACCESS_REQUIRED", "Cannot allocate handle"))?;
            let (_, app) = world
                .resolve(&handle)
                .ok_or(("APP_ACCESS_REQUIRED", "Application expired"))?;
            return Ok(selection_with_icon(
                &handle,
                &name,
                true,
                &app.authorization,
                Path::new(""),
                Some(crate::artwork::visual_icon(&candidate.app_id)),
            ));
        }
        let current_match = atspi_running
            .iter()
            .chain(running.iter())
            .any(|row| row.world == WorldId::CurrentDesktop && row.selected(selector));
        let other_match = running
            .iter()
            .any(|row| row.world == WorldId::VirtualScreen && row.selected(selector));
        if current_match {
            return Err((
                "INTERACTION_UNAVAILABLE",
                "No matching Current Desktop window is available through visual interaction",
            ));
        }
        if other_match {
            return Err((
                "APP_MODE_MISMATCH",
                "No matching instance runs in the requested mode; select a target in the other mode explicitly",
            ));
        }
        if installed.is_none() {
            return Err(("APP_NOT_FOUND", "Select an application by id"));
        }
    }
    let mut groups: BTreeMap<(u8, String), Vec<&atspi::Running>> = BTreeMap::new();
    for row in atspi_running.iter().chain(running.iter()) {
        if row.selected(selector) || installed.is_some_and(|entry| same_installed(row, entry)) {
            groups
                .entry((world_key(row.world), row.id.clone()))
                .or_default()
                .push(row);
        }
    }
    if !groups.is_empty() {
        let mut in_mode: Vec<_> = groups
            .iter()
            .filter(|((key, _), _)| *key == world_key(mode))
            .collect();
        if in_mode.is_empty() {
            return Err((
                "APP_MODE_MISMATCH",
                "No matching instance runs in the requested mode; select a target in the other mode explicitly",
            ));
        }
        if in_mode.len() > 1 {
            return Err((
                "AMBIGUOUS_APP",
                "Multiple running instances match; use an id from this discovery",
            ));
        }
        let rows = in_mode.remove(0).1;
        let wanted = match interaction {
            crate::world::Interaction::Atspi => rows
                .iter()
                .copied()
                .find(|r| matches!(r.target, Target::Atspi { .. })),
            crate::world::Interaction::Visual => rows
                .iter()
                .copied()
                .find(|r| matches!(r.target, Target::Visual { .. })),
        }
        .ok_or((
            "INTERACTION_UNAVAILABLE",
            "The requested interaction is not available for this application; choose one reported as usable or change it explicitly",
        ))?;
        let world = match mode {
            WorldId::CurrentDesktop => &mut worlds.current,
            WorldId::VirtualScreen => &mut worlds.virtual_screen,
        };
        let name = wanted.name.clone();
        check()?;
        let handle = world
            .select_as(wanted.target.clone(), name.clone(), &wanted.id, interaction)
            .map_err(|_| ("APP_ACCESS_REQUIRED", "Cannot allocate handle"))?;
        let (_, app) = world
            .resolve(&handle)
            .ok_or(("APP_ACCESS_REQUIRED", "Application expired"))?;
        return Ok(selection(
            &handle,
            &name,
            true,
            &app.authorization,
            Path::new(&wanted.exe),
        ));
    }
    let Some(e) = installed else {
        return Err(("APP_NOT_FOUND", "Select an application by id"));
    };
    let path = executable(&e.argv[0]).unwrap_or_else(|| PathBuf::from(&e.argv[0]));
    let id = digest(&["pending", &e.id, &e.argv.join("\0")]);
    let world = match mode {
        WorldId::CurrentDesktop => &mut worlds.current,
        WorldId::VirtualScreen => &mut worlds.virtual_screen,
    };
    let handle = world
        .select_as(
            Target::Pending {
                entry: e.id.clone(),
                argv: e.argv.clone(),
            },
            e.name.clone(),
            &id,
            interaction,
        )
        .map_err(|_| ("APP_ACCESS_REQUIRED", "Cannot allocate handle"))?;
    let (_, app) = world
        .resolve(&handle)
        .ok_or(("APP_ACCESS_REQUIRED", "Application expired"))?;
    Ok(selection(
        &handle,
        &e.name,
        false,
        &app.authorization,
        &path,
    ))
}

/// Change only the interaction preference of a live, identity-verified application.
pub fn set_interaction<S, F>(
    worlds: &mut Worlds<crate::atspi::Bus, S, F>,
    session: Option<&crate::session::Session>,
    params: &Value,
    check: &dyn Fn() -> Result<(), Failure>,
) -> Result<Value, Failure> {
    use crate::{
        atspi,
        world::{Interaction, Target, WorldId},
    };
    let access = ("APP_ACCESS_REQUIRED", "Select the application first");
    let handle = params["appHandle"].as_str().ok_or(access)?;
    let desired = params["interaction"]
        .as_str()
        .and_then(Interaction::parse)
        .ok_or(("INVALID_ARGUMENT", "interaction must be at-spi or visual"))?;
    let (world_id, target, current, pid, exe) = {
        let owner = worlds.owner(handle).ok_or(access)?;
        let world_id = owner.id();
        let (_, app) = owner.resolve(handle).ok_or(access)?;
        if matches!(app.target, Target::Pending { .. }) {
            return Err((
                "UNSUPPORTED_OPERATION",
                "Interaction can be changed only for a live application; choose it when selecting or launching",
            ));
        }
        let current = app.interaction;
        if matches!(app.target, Target::DesktopVisual { .. }) {
            if desired == current {
                return Ok(json!({"interaction":desired.key(),"changed":false}));
            }
            return Err((
                "INTERACTION_UNAVAILABLE",
                "A Current Desktop visual locator cannot be switched in place; select another mode and interaction explicitly",
            ));
        }
        let pid = match &app.target {
            Target::Atspi { pid, .. } | Target::Visual { pid, .. } => *pid,
            Target::Pending { .. } | Target::DesktopVisual { .. } => unreachable!(),
        };
        let exe = match &app.target {
            Target::Atspi { executable, .. } | Target::Visual { executable, .. } => {
                executable.clone()
            }
            Target::Pending { .. } | Target::DesktopVisual { .. } => unreachable!(),
        };
        (world_id, app.target.clone(), app.interaction, pid, exe)
    };
    // Verify the original application before even an idempotent success.
    match &target {
        Target::Atspi { peer, .. } => {
            let bus = worlds.owner(handle).and_then(|w| w.bus()).ok_or((
                "APP_ACCESS_REVOKED",
                "Application connection is unavailable",
            ))?;
            if bus.identity(peer) != Some((pid, exe.clone())) {
                return Err((
                    "APP_ACCESS_REVOKED",
                    "Application identity changed; select it again",
                ));
            }
        }
        Target::Visual { .. } => {
            crate::visual::verify(&target)?;
        }
        Target::Pending { .. } | Target::DesktopVisual { .. } => unreachable!(),
    }
    if desired == current {
        return Ok(json!({"interaction":desired.key(),"changed":false}));
    }
    let replacement = match desired {
        Interaction::Visual => {
            if world_id != WorldId::VirtualScreen {
                return Err((
                    "INTERACTION_UNAVAILABLE",
                    "This Current Desktop application cannot switch to visual in place; select a current visual window with getApp",
                ));
            }
            let session = session.ok_or((
                "INTERACTION_UNAVAILABLE",
                "No virtual visual surface is available",
            ))?;
            let rows = crate::visual::Source::windows(session, check)?;
            let bus = worlds.owner(handle).and_then(|w| w.bus()).ok_or((
                "APP_ACCESS_REVOKED",
                "Application connection is unavailable",
            ))?;
            let mut visual = vec![];
            crate::visual::merge(&mut visual, world_id, Some(bus), &rows, check)?;
            let matches: Vec<_> = visual
                .into_iter()
                .filter(|row| row.pid == pid && row.exe == exe)
                .collect();
            if matches.len() != 1 {
                return Err((
                    "INTERACTION_UNAVAILABLE",
                    "This running application has no unique visual window identity",
                ));
            }
            matches[0].target.clone()
        }
        Interaction::Atspi => {
            let owner = worlds.owner(handle).ok_or(access)?;
            let mut rows = atspi::running(owner, check)?
                .into_iter()
                .filter(|row| row.pid == pid && row.exe == exe);
            let first = rows.next().ok_or((
                "INTERACTION_UNAVAILABLE",
                "This running process has no verified AT-SPI application object",
            ))?;
            if rows.next().is_some() {
                return Err((
                    "INTERACTION_UNAVAILABLE",
                    "Multiple AT-SPI peers match this process, so the original object cannot be identified",
                ));
            }
            first.target
        }
    };
    // All checks succeeded; perform the in-place change and invalidate every old observation.
    worlds
        .owner(handle)
        .ok_or(access)?
        .switch_interaction(handle, replacement, desired)
        .ok_or(access)?;
    Ok(json!({"interaction":desired.key(),"changed":true}))
}

/// Configure a pending launch in the handle's environment with the explicitly
/// requested interaction preference.
pub fn configure_launch<S, F>(
    worlds: &mut Worlds<crate::atspi::Bus, S, F>,
    params: &Value,
) -> Result<Value, Failure> {
    use crate::world::{Interaction, Target, WorldId};
    let access = ("APP_ACCESS_REQUIRED", "Select the application first");
    let handle = params["appHandle"].as_str().ok_or(access)?;
    let mode = params["mode"]
        .as_str()
        .ok_or(("INVALID_ARGUMENT", "launchApp requires mode"))?;
    let desired = params["interaction"]
        .as_str()
        .and_then(Interaction::parse)
        .ok_or(("INVALID_ARGUMENT", "interaction must be at-spi or visual"))?;
    if mode != "current" && mode != "virtual" {
        return Err(("INVALID_ARGUMENT", "mode must be current or virtual"));
    }
    let owner = worlds.owner(handle).ok_or(access)?;
    let expected = if mode == "current" {
        WorldId::CurrentDesktop
    } else {
        WorldId::VirtualScreen
    };
    if owner.id() != expected {
        return Err((
            "APP_MODE_MISMATCH",
            "The pending launch belongs to another environment; select it again with the desired mode",
        ));
    }
    let (_, app) = owner.resolve(handle).ok_or(access)?;
    if !matches!(app.target, Target::Pending { .. }) {
        return Err((
            "UNSUPPORTED_OPERATION",
            "Application already running; launching a new instance is unavailable",
        ));
    }
    let changed = app.interaction != desired;
    app.interaction = desired;
    Ok(json!({"interaction":desired.key(),"changed":changed}))
}

pub fn selection(handle: &str, name: &str, running: bool, id: &str, path: &Path) -> Value {
    let mut authorization = json!({"id":id,"name":name,"persistable":false});
    if !path.as_os_str().is_empty() {
        authorization["executablePath"] = json!(path);
    }
    let mut result =
        json!({"appHandle":handle,"name":name,"running":running,"authorization":authorization});
    if let Some(icon) = crate::artwork::icon(path) {
        result["applicationIcon"] = Value::String(icon);
    }
    result
}

pub fn selection_with_icon(
    handle: &str,
    name: &str,
    running: bool,
    id: &str,
    path: &Path,
    fallback_icon: Option<String>,
) -> Value {
    let mut result = selection(handle, name, running, id, path);
    if !result
        .as_object()
        .is_some_and(|value| value.contains_key("applicationIcon"))
    {
        if let Some(icon) = fallback_icon {
            result["applicationIcon"] = Value::String(icon);
        }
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

    #[test]
    fn selection_omits_missing_executable_path() {
        let id = "a".repeat(64);
        let selected = selection("linux:visual-1", "Clash Verge", true, &id, Path::new(""));
        assert_eq!(selected["appHandle"], "linux:visual-1");
        assert_eq!(selected["name"], "Clash Verge");
        assert_eq!(selected["running"], true);
        let authorization = selected["authorization"].as_object().unwrap();
        assert_eq!(authorization.len(), 3);
        assert_eq!(authorization["id"], id);
        assert_eq!(authorization["name"], "Clash Verge");
        assert_eq!(authorization["persistable"], false);
        assert!(!authorization.contains_key("executablePath"));
    }

    #[test]
    fn selection_preserves_nonempty_executable_path() {
        let id = "b".repeat(64);
        let selected = selection(
            "linux:virtual-1",
            "Editor",
            true,
            &id,
            Path::new("/nonexistent/fixture-editor"),
        );
        assert_eq!(
            selected["authorization"]["executablePath"],
            "/nonexistent/fixture-editor"
        );
        assert_eq!(selected["authorization"]["id"], id);
        assert_eq!(selected["authorization"]["persistable"], false);
    }

    #[test]
    fn visual_locator_icon_is_presentation_only() {
        let id = "c".repeat(64);
        let artwork = "data:image/png;base64,AAAA";
        let selected = selection_with_icon(
            "real:0:locator",
            "Painter",
            true,
            &id,
            Path::new(""),
            Some(artwork.into()),
        );
        assert_eq!(selected["applicationIcon"], artwork);
        assert_eq!(selected["authorization"]["id"], id);
        assert!(!selected["authorization"]
            .as_object()
            .unwrap()
            .contains_key("executablePath"));
    }
}
