//! Linux CUA driver with per-connection application and display state.
use serde::Deserialize;
use serde_json::{json, Value};
mod runtime;
use std::io::{self, BufRead, BufReader, Read};
use std::sync::{atomic::AtomicBool, Arc};

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Hello {
    #[serde(rename = "type")]
    kind: String,
    protocol: u8,
    config: Config,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    max_response_bytes: usize,
    ax_timeout_ms: u64,
    screenshot_timeout_ms: u64,
    indicator: bool,
    #[serde(default)]
    save_screen_capture_authorization: bool,
}

impl Config {
    // Consume exactly the first line, retaining any pipelined request in the same reader.
    fn read(input: &mut impl BufRead) -> io::Result<Self> {
        let mut line = Vec::new();
        input.take(8192).read_until(b'\n', &mut line)?;
        if !line.ends_with(b"\n") {
            return Err(invalid("missing, incomplete or oversized driver hello"));
        }
        let Hello {
            kind,
            protocol,
            config,
        } = serde_json::from_slice(&line)?;
        if kind != "hello" || protocol != 1 {
            return Err(invalid("expected driver hello protocol 1"));
        }
        if config.max_response_bytes == 0
            || config.ax_timeout_ms == 0
            || config.screenshot_timeout_ms == 0
        {
            return Err(invalid("driver limits must be positive"));
        }
        Ok(config)
    }
}

fn dispatch(method: &str) -> Result<Value, (&'static str, &'static str)> {
    let permissions = json!({"accessibility":false,"screenRecording":false});
    match method {
        "permissionStatus" => {
            let mut status = permissions;
            status["platform"] = json!("linux");
            status["helper"] = json!({"name":"AT-SPI"});
            // The Linux host extension historically read this field. The Host
            // takes explicit system input from capabilities.systemInput at the
            // top level, so only this extension result retains the legacy key.
            status["systemInput"] = json!(false);
            Ok(status)
        }
        "getCapabilities" => Ok(json!({"permissions":permissions,"sessionLocked":null})),
        // Until selection exists, no handle can belong to this connection.
        "launchApp" | "listWindows" | "getState" | "listActions" | "performAction" | "invoke"
        | "click" | "setValue" | "screenshot" | "typeText" | "pressKey" | "sendKeyEvent"
        | "mouseMove" | "toggleMouse" | "paste" => {
            Err(("APP_ACCESS_REQUIRED", "Select the application first"))
        }
        _ => Err((
            "UNSUPPORTED_OPERATION",
            "Operation unavailable in this driver",
        )),
    }
}

fn apply_permission_probes(
    method: &str,
    result: &mut Value,
    accessibility: bool,
    sources: dsh_cua_linux_driver::portal::CaptureSources,
    system_input: bool,
) {
    let permissions = if method == "permissionStatus" {
        &mut *result
    } else {
        &mut result["permissions"]
    };
    permissions["accessibility"] = json!(accessibility);
    permissions["screenRecording"] = json!(sources.any());
    if method == "permissionStatus" {
        // Only the Linux status extension can distinguish the two routes.
        permissions["monitorCapture"] = json!(sources.monitor);
        permissions["windowCapture"] = json!(sources.window);
        permissions["systemInput"] = json!(system_input);
    }
}

fn reply(frame: &Value, limit: usize, result: runtime::Result<Value>) -> io::Result<Vec<u8>> {
    let id = frame["id"]
        .as_str()
        .ok_or_else(|| invalid("missing request id"))?;
    let response = match result {
        Ok(value) => json!({"id":id,"result":value}),
        Err((code, message)) => json!({"id":id,"error":{"code":code,"message":message}}),
    };
    let mut data = serde_json::to_vec(&response)?;
    if data.len() >= limit {
        data = serde_json::to_vec(&json!({"id":id,"error":{
            "code":"NATIVE_RESPONSE_LIMIT","message":"Reduce tree limits"
        }}))?;
        if data.len() >= limit {
            return Err(invalid("response limit cannot fit error and request id"));
        }
    }
    data.push(b'\n');
    Ok(data)
}

fn main() -> io::Result<()> {
    use dsh_cua_linux_driver::{apps, current_visual, launch, tree, world::Worlds};
    let mut worlds = Worlds::<
        dsh_cua_linux_driver::atspi::Bus,
        tree::Snapshot,
        dsh_cua_linux_driver::capture::Frame,
    >::default();
    // Current Desktop kernel devices are opened lazily, after a request has
    // passed authorization, identity and geometry checks.
    let mut current_input: Option<dsh_cua_linux_driver::uinput::Device> = None;
    if std::env::args_os().len() != 1 {
        return Err(invalid(
            "expected configuration on stdin, not positional arguments",
        ));
    }
    let mut input = BufReader::new(io::stdin());
    let config = Config::read(&mut input)?;
    let mut display = current_visual::Display::new(config.save_screen_capture_authorization);
    let limit = config.max_response_bytes;
    let mut ui = dsh_cua_linux_driver::ui::events::Ui::new(config.indicator);
    let stop = Arc::new(AtomicBool::new(false));
    signal_hook::flag::register(signal_hook::consts::SIGTERM, stop.clone())?;
    runtime::run(
        input,
        io::stdout().lock(),
        runtime::Limits {
            limit,
            ax_ms: config.ax_timeout_ms,
            capture_ms: config.screenshot_timeout_ms,
        },
        stop,
        |request| {
            let Some(request) = request else {
                return Ok(Value::Null);
            };
            if let Some(persist) = request.capture_policy {
                display.set_persistence(persist);
                request.check()?;
            }
            let params = &request.frame["params"];
            let mut pointer_hint: Option<dsh_cua_linux_driver::input::PointerHint> = None;
            let result = match (
                request.frame["method"].as_str(),
                request.frame["params"].as_object(),
            ) {
                (Some(method @ ("listApps" | "findApps" | "getApp")), Some(_)) => {
                    apps::discover(&mut worlds, method, &request.frame["params"], &|| {
                        request.check()
                    })
                }
                (Some("launchApp"), Some(_)) => {
                    launch::launch(&mut worlds, &request.frame["params"], &|| request.check())
                }
                (Some("activate"), Some(_)) => dsh_cua_linux_driver::focus::activate(
                    &mut worlds,
                    &request.frame["params"],
                    &|| request.check(),
                ),
                (Some(method @ ("getCapabilities" | "permissionStatus")), Some(_)) => {
                    let mut result = dispatch(method)?;
                    let accessibility =
                        dsh_cua_linux_driver::atspi::roots(&mut worlds.current).is_some();
                    let sources = dsh_cua_linux_driver::portal::capture_sources();
                    let system_input = method == "permissionStatus"
                        && dsh_cua_linux_driver::uinput::available()
                        && dsh_cua_linux_driver::desktop::available(&|| request.check());
                    apply_permission_probes(
                        method,
                        &mut result,
                        accessibility,
                        sources,
                        system_input,
                    );
                    Ok(result)
                }
                (
                    Some(
                        method @ ("listWindows" | "getState" | "listActions" | "invoke"
                        | "performAction" | "setValue"),
                    ),
                    Some(_),
                ) => {
                    if let Some(result) = current_visual::route(
                        &mut worlds,
                        &mut display,
                        method,
                        &request.frame["params"],
                        limit,
                        &|| request.check(),
                    ) {
                        result
                    } else {
                        tree::operation(&mut worlds, method, &request.frame["params"], &|| {
                            request.check()
                        })
                    }
                }
                (Some("click"), Some(_))
                    if request.frame["params"]["elementId"].is_string()
                        && request.frame["params"]["useSystemInput"] != true =>
                {
                    tree::operation(&mut worlds, "click", &request.frame["params"], &|| {
                        request.check()
                    })
                }
                (
                    Some(
                        method @ ("click" | "mouseMove" | "toggleMouse" | "typeText" | "pressKey"
                        | "sendKeyEvent" | "paste"),
                    ),
                    Some(_),
                ) => {
                    let (result, hint) = dsh_cua_linux_driver::input::route_traced(
                        &mut worlds,
                        &mut current_input,
                        method,
                        &request.frame["params"],
                        &|| request.check(),
                    );
                    pointer_hint = hint;
                    result
                }
                (Some("screenshot"), Some(_)) => {
                    let result = if let Some(result) = current_visual::route(
                        &mut worlds,
                        &mut display,
                        "screenshot",
                        &request.frame["params"],
                        limit,
                        &|| request.check(),
                    ) {
                        result
                    } else {
                        tree::screenshot(&mut worlds, &request.frame["params"], limit, &|| {
                            request.check()
                        })
                    }?;
                    let response = json!({"id":request.frame["id"],"result":result});
                    if serde_json::to_vec(&response).map_or(true, |b| b.len() >= limit)
                        || request.check().is_err()
                    {
                        if let Some(handle) = request.frame["params"]["appHandle"].as_str() {
                            if let Some((_, app)) =
                                worlds.owner(handle).and_then(|w| w.resolve(handle))
                            {
                                app.frame = None;
                            }
                        }
                        request.check()?;
                        return Err(dsh_cua_linux_driver::capture::LIMIT);
                    }
                    Ok(result)
                }
                (Some("applicationIcons"), Some(_)) => {
                    let paths = request.frame["params"]["paths"]
                        .as_array()
                        .ok_or(("INVALID_ARGUMENT", "Expected paths"))?;
                    let mut icons = serde_json::Map::new();
                    let mut seen = std::collections::HashSet::new();
                    for path in paths
                        .iter()
                        .filter_map(Value::as_str)
                        .filter(|p| seen.insert(*p))
                    {
                        request.check()?;
                        if let Some(icon) =
                            dsh_cua_linux_driver::artwork::icon(std::path::Path::new(path))
                        {
                            icons.insert(path.to_owned(), Value::String(icon));
                        }
                    }
                    Ok(Value::Object(icons))
                }
                (Some("getActionSchema"), Some(_)) => Ok(
                    json!({"type":"object","properties":{"argument":{"not":{}}},"required":[],"additionalProperties":false}),
                ),
                (Some(method), Some(_)) => dispatch(method),
                _ => Err(("INVALID_ARGUMENT", "Expected method and params")),
            };
            if result.is_ok() {
                ui.annotate(&mut worlds, params, &|| request.check());
                if let Some(hint) = pointer_hint {
                    ui.pointer(&hint);
                }
            }
            result
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_counts_utf8_and_newline() {
        let reply = |frame: &Value, limit| super::reply(frame, limit, dispatch("permissionStatus"));
        let frame = json!({"id":"测试", "method":"permissionStatus", "params":{}});
        let bytes = reply(&frame, 4096).unwrap();
        assert_eq!(reply(&frame, bytes.len()).unwrap(), bytes);
        let shorter = reply(&frame, bytes.len() - 1).unwrap();
        let error: Value = serde_json::from_slice(&shorter).unwrap();
        assert_eq!(error["error"]["code"], "NATIVE_RESPONSE_LIMIT");
        assert!(reply(&frame, shorter.len() - 1).is_err());
    }

    #[test]
    fn permission_probes_are_independent() {
        use dsh_cua_linux_driver::portal::CaptureSources;
        for (monitor, window) in [(true, false), (false, true), (true, true), (false, false)] {
            let sources = CaptureSources { monitor, window };
            for (ax, input) in [(true, false), (false, true)] {
                let mut status = dispatch("permissionStatus").unwrap();
                apply_permission_probes("permissionStatus", &mut status, ax, sources, input);
                assert_eq!(
                    status,
                    json!({
                        "platform": "linux",
                        "helper": {"name": "AT-SPI"},
                        "accessibility": ax,
                        "screenRecording": monitor || window,
                        "monitorCapture": monitor,
                        "windowCapture": window,
                        "systemInput": input,
                    })
                );

                let mut caps = dispatch("getCapabilities").unwrap();
                apply_permission_probes("getCapabilities", &mut caps, ax, sources, input);
                assert_eq!(
                    caps,
                    json!({
                        "permissions": {"accessibility": ax, "screenRecording": monitor || window},
                        "sessionLocked": null,
                    })
                );
            }
        }
    }

    #[test]
    fn hello_is_bounded_and_keeps_the_first_request() {
        let hello = json!({"type":"hello","protocol":1,"config":{
            "axTimeoutMs":500,"maxResponseBytes":4096,"screenshotTimeoutMs":1000,
            "indicator":false,"saveScreenCaptureAuthorization":true
        }});
        let bytes = format!("{hello}\nrequest\n");
        let mut input = bytes.as_bytes();
        let config = Config::read(&mut input).unwrap();
        assert!(!config.indicator && config.save_screen_capture_authorization);
        assert_eq!(input, b"request\n");
        assert!(Config::read(&mut hello.to_string().as_bytes()).is_err());
        assert!(Config::read(&mut format!("{}{hello}\n", " ".repeat(8192)).as_bytes()).is_err());
        for (key, bad) in [
            ("maxResponseBytes", json!(0)),
            ("axTimeoutMs", json!(-1)),
            ("screenshotTimeoutMs", json!(0)),
            ("capture", json!("off")),
            ("indicator", json!("false")),
            ("unknown", json!(true)),
        ] {
            let mut frame = hello.clone();
            frame["config"][key] = bad;
            assert!(Config::read(&mut format!("{frame}\n").as_bytes()).is_err());
        }
        let mut removed = hello.clone();
        removed["config"]["virtualScreen"] = json!({"width":800,"height":600});
        assert!(Config::read(&mut format!("{removed}\n").as_bytes()).is_err());
    }
}
