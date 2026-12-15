//! Linux CUA driver with per-connection application and display state.
use serde_json::{json, Value};
mod runtime;
use std::io::{self, BufReader};
use std::sync::{atomic::AtomicBool, Arc};

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[derive(Clone, Copy)]
struct Config {
    limit: usize,
    ax_ms: u64,
    capture_ms: u64,
}

impl Config {
    fn parse(args: &[String]) -> io::Result<Self> {
        let usage = || invalid("expected axTimeoutMs maxResponseBytes [screenshotTimeoutMs]");
        if !(2..=3).contains(&args.len()) {
            return Err(usage());
        }
        let number = |s: &String| s.parse::<u64>().ok().filter(|&v| v > 0).ok_or_else(usage);
        Ok(Self {
            ax_ms: number(&args[0])?,
            limit: usize::try_from(number(&args[1])?).map_err(|_| usage())?,
            capture_ms: args.get(2).map(number).transpose()?.unwrap_or(30_000),
        })
    }
}

fn dispatch(method: &str) -> Result<Value, (&'static str, &'static str)> {
    let permissions = json!({"accessibility":false,"screenRecording":false,"systemInput":false});
    match method {
        "permissionStatus" => {
            let mut status = permissions;
            status["platform"] = json!("linux");
            status["helper"] = json!({"name":"AT-SPI"});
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
    use dsh_cua_linux_driver::{apps, launch, session::Session, world::Worlds};
    let mut screen: Option<Session> = None;
    use dsh_cua_linux_driver::{tree, visual};
    let mut worlds = Worlds::<
        dsh_cua_linux_driver::atspi::Bus,
        tree::Snapshot,
        dsh_cua_linux_driver::capture::Frame,
    >::default();
    // Current Desktop kernel devices are opened lazily, after a request has
    // passed authorization, identity and geometry checks.
    let mut current_input: Option<dsh_cua_linux_driver::uinput::Device> = None;
    let mut ui = dsh_cua_linux_driver::ui::events::Ui::new();
    let config = Config::parse(&std::env::args().skip(1).collect::<Vec<_>>())?;
    let stop = Arc::new(AtomicBool::new(false));
    signal_hook::flag::register(signal_hook::consts::SIGTERM, stop.clone())?;
    runtime::run(
        BufReader::new(io::stdin()),
        io::stdout().lock(),
        config,
        stop,
        |request| {
            let Some(request) = request else {
                if screen.as_mut().is_some_and(Session::finished) {
                    ui.preview.close();
                    worlds.virtual_screen.invalidate();
                    screen = None;
                }
                return Ok(Value::Null);
            };
            let method_name = request.frame["method"].as_str().unwrap_or_default();
            let params = &request.frame["params"];
            let mut pointer_hint: Option<dsh_cua_linux_driver::input::PointerHint> = None;
            let result = match (
                request.frame["method"].as_str(),
                request.frame["params"].as_object(),
            ) {
                (Some(method @ ("listApps" | "findApps" | "getApp")), Some(_)) => apps::discover(
                    &mut worlds,
                    screen.as_ref(),
                    method,
                    &request.frame["params"],
                    &|| request.check(),
                ),
                (Some("launchApp"), Some(_)) => {
                    launch::launch(&mut worlds, &mut screen, &request.frame["params"], &|| {
                        request.check()
                    })
                }
                (Some("activate"), Some(_)) => dsh_cua_linux_driver::focus::activate(
                    &mut worlds,
                    &request.frame["params"],
                    &|| request.check(),
                ),
                (Some(method @ ("getCapabilities" | "permissionStatus")), Some(_)) => {
                    let mut result = dispatch(method)?;
                    if dsh_cua_linux_driver::atspi::roots(&mut worlds.current).is_some() {
                        let permissions = if method == "permissionStatus" {
                            &mut result
                        } else {
                            &mut result["permissions"]
                        };
                        permissions["accessibility"] = json!(true);
                        permissions["systemInput"] = json!(
                            dsh_cua_linux_driver::uinput::available()
                                && dsh_cua_linux_driver::capture::umbriel().is_some()
                        );
                        permissions["screenRecording"] =
                            json!(if dsh_cua_linux_driver::portal::selected() {
                                dsh_cua_linux_driver::portal::available()
                            } else {
                                std::env::var("DSH_CUA_CAPTURE").map_or(true, |m| m == "verified")
                                    && dsh_cua_linux_driver::capture::umbriel().is_some()
                                    && apps::executable("grim").is_some()
                            });
                    }
                    Ok(result)
                }
                (
                    Some(
                        method @ ("listWindows" | "getState" | "listActions" | "invoke"
                        | "performAction" | "setValue"),
                    ),
                    Some(_),
                ) => visual::route(
                    &mut worlds,
                    screen.as_ref(),
                    method,
                    &request.frame["params"],
                    config.limit,
                    &|| request.check(),
                )
                .unwrap_or_else(|| {
                    tree::operation(
                        &mut worlds,
                        screen.as_ref(),
                        method,
                        &request.frame["params"],
                        &|| request.check(),
                    )
                }),
                (Some("click"), Some(_))
                    if request.frame["params"]["elementId"].is_string()
                        && request.frame["params"]["useSystemInput"] != true =>
                {
                    tree::operation(
                        &mut worlds,
                        screen.as_ref(),
                        "click",
                        &request.frame["params"],
                        &|| request.check(),
                    )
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
                        screen.as_mut(),
                        &mut current_input,
                        method,
                        &request.frame["params"],
                        &|| request.check(),
                    );
                    pointer_hint = hint;
                    result
                }
                (Some("screenshot"), Some(_)) => {
                    let result = visual::route(
                        &mut worlds,
                        screen.as_ref(),
                        "screenshot",
                        &request.frame["params"],
                        config.limit,
                        &|| request.check(),
                    )
                    .unwrap_or_else(|| {
                        tree::screenshot(
                            &mut worlds,
                            screen.as_ref(),
                            &request.frame["params"],
                            config.limit,
                            &|| request.check(),
                        )
                    })?;
                    let response = json!({"id":request.frame["id"],"result":result});
                    if serde_json::to_vec(&response).map_or(true, |b| b.len() >= config.limit)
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
                if method_name == "launchApp" {
                    ui.offer_preview(screen.as_ref());
                } else {
                    if let Some(hint) = pointer_hint {
                        ui.pointer(&hint);
                    }
                    ui.annotate(&mut worlds, screen.as_ref(), params, &|| request.check());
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
    fn invalid_limits_rejected() {
        for bad in ["0", "-1", "NaN"] {
            assert!(Config::parse(&["500".into(), bad.into()]).is_err());
        }
    }
}
