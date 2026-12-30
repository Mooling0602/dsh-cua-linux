//! Single request worker; the reader can interrupt it without owning device state.
use super::invalid;
use serde_json::Value;
use std::io::{self, BufRead, Write};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};
use std::time::{Duration, Instant};

pub type Failure = (&'static str, &'static str);
pub type Result<T> = std::result::Result<T, Failure>;
// Leave the launch loop and its process-group cleanup time to return a
// specific launch failure before the request itself is interrupted.
const LAUNCH_REQUEST_GRACE_MS: u64 = 2_000;

#[derive(Clone, Copy)]
pub struct Limits {
    pub limit: usize,
    pub ax_ms: u64,
    pub capture_ms: u64,
}

pub struct Request {
    pub frame: Value,
    pub capture_policy: Option<bool>,
    cancelled: Arc<AtomicBool>,
    stopping: Arc<AtomicBool>,
    deadline: Instant,
}

impl Request {
    pub fn check(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Acquire) || self.stopping.load(Ordering::Acquire) {
            Err((
                "NATIVE_CANCELLED",
                "Request interrupted; inspect fresh state",
            ))
        } else if Instant::now() >= self.deadline {
            Err(("NATIVE_TIMEOUT", "Request timed out; inspect fresh state"))
        } else {
            Ok(())
        }
    }
}

fn read(
    input: impl BufRead,
    tx: mpsc::SyncSender<Request>,
    stop: Arc<AtomicBool>,
    config: Limits,
) -> io::Result<()> {
    let mut active: Option<(String, Arc<AtomicBool>)> = None;
    // Retain the latest override even if the accompanying request is cancelled
    // before dispatch. None keeps the initial policy from hello.
    let mut capture_policy = None;
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let frame: Value =
            serde_json::from_str(&line).map_err(|_| invalid("invalid JSON frame"))?;
        if frame["type"] == "capturePolicy" {
            capture_policy = Some(
                frame["saveScreenCaptureAuthorization"]
                    .as_bool()
                    .filter(|_| frame.as_object().is_some_and(|fields| fields.len() == 2))
                    .ok_or_else(|| invalid("invalid capture policy"))?,
            );
            continue;
        }
        if frame["type"] == "cancel" {
            if let Some((id, flag)) = &active {
                if frame["id"].is_null() || frame["id"] == *id {
                    flag.store(true, Ordering::Release);
                }
            }
            continue;
        }
        let id = frame["id"]
            .as_str()
            .ok_or_else(|| invalid("missing request id"))?;
        if active
            .as_ref()
            .is_some_and(|(_, flag)| Arc::strong_count(flag) > 1)
        {
            return Err(invalid("overlapping requests"));
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        active = Some((id.to_owned(), cancelled.clone()));
        let ms = match frame["method"].as_str() {
            Some("screenshot") => config.capture_ms,
            Some("launchApp") => {
                u64::try_from(dsh_cua_linux_driver::launch::LAUNCH_DEADLINE.as_millis())
                    .unwrap_or(u64::MAX)
                    .saturating_add(LAUNCH_REQUEST_GRACE_MS)
            }
            _ => config.ax_ms,
        };
        let deadline = Instant::now()
            .checked_add(Duration::from_millis(ms))
            .ok_or_else(|| invalid("invalid timeout"))?;
        tx.send(Request {
            frame,
            capture_policy,
            cancelled,
            stopping: stop.clone(),
            deadline,
        })
        .map_err(|_| invalid("worker stopped"))?;
    }
    Ok(())
}

pub fn run(
    input: impl BufRead + Send + 'static,
    mut output: impl Write,
    config: Limits,
    stop: Arc<AtomicBool>,
    mut dispatch: impl FnMut(Option<&Request>) -> Result<Value>,
) -> io::Result<()> {
    let (tx, rx) = mpsc::sync_channel(1);
    let stopping = stop.clone();
    let reader = std::thread::spawn(move || {
        let result = read(input, tx, stopping.clone(), config);
        stopping.store(true, Ordering::Release);
        result
    });
    loop {
        let request = match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(request) => request,
            Err(mpsc::RecvTimeoutError::Timeout) if stop.load(Ordering::Acquire) => return Ok(()),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _ = dispatch(None);
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return reader.join().map_err(|_| invalid("reader stopped"))?
            }
        };
        let result = request.check().and_then(|_| dispatch(Some(&request)));
        let bytes = super::reply(&request.frame, config.limit, request.check().and(result))?;
        drop(request);
        output.write_all(&bytes)?;
        output.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;
    use std::os::unix::net::UnixStream;

    #[test]
    fn interrupt_while_dispatching() {
        let (mut host, worker) = UnixStream::pair().unwrap();
        host.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let (ready, started) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let config = Limits {
                limit: 4096,
                ax_ms: 5000,
                capture_ms: 5000,
            };
            run(
                BufReader::new(worker.try_clone().unwrap()),
                worker,
                config,
                Arc::default(),
                |req| {
                    let Some(req) = req else {
                        return Ok(Value::Null);
                    };
                    if req.frame["id"] == "two" {
                        assert_eq!(req.capture_policy, Some(false));
                        return Ok(Value::Null);
                    }
                    assert_eq!(req.capture_policy, None);
                    ready.send(()).unwrap();
                    loop {
                        req.check()?;
                        std::thread::sleep(Duration::from_millis(2));
                    }
                },
            )
        });
        host.write_all(b"{\"id\":\"one\",\"method\":\"block\",\"params\":{}}\n")
            .unwrap();
        started.recv_timeout(Duration::from_secs(1)).unwrap();
        host.write_all(b"{\"type\":\"capturePolicy\",\"saveScreenCaptureAuthorization\":false}\n")
            .unwrap();
        host.write_all(b"{\"id\":\"one\",\"type\":\"cancel\"}\n")
            .unwrap();
        let mut response = String::new();
        BufReader::new(&host).read_line(&mut response).unwrap();
        let value: Value = serde_json::from_str(&response).unwrap();
        assert_eq!(value["error"]["code"], "NATIVE_CANCELLED");
        host.write_all(b"{\"id\":\"two\",\"method\":\"probe\",\"params\":{}}\n")
            .unwrap();
        response.clear();
        BufReader::new(&host).read_line(&mut response).unwrap();
        let value: Value = serde_json::from_str(&response).unwrap();
        assert_eq!(value, serde_json::json!({"id":"two","result":null}));
        drop(host);
        thread.join().unwrap().unwrap();
    }

    #[test]
    fn launch_request_survives_the_accessibility_timeout() {
        let (mut host, worker) = UnixStream::pair().unwrap();
        host.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let thread = std::thread::spawn(move || {
            let config = Limits {
                limit: 4096,
                ax_ms: 20,
                capture_ms: 5000,
            };
            run(
                BufReader::new(worker.try_clone().unwrap()),
                worker,
                config,
                Arc::default(),
                |request| {
                    let Some(request) = request else {
                        return Ok(Value::Null);
                    };
                    let start = Instant::now();
                    while start.elapsed() < Duration::from_millis(80) {
                        request.check()?;
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Ok(serde_json::json!({"handle": "launched"}))
                },
            )
        });
        host.write_all(b"{\"id\":\"launch\",\"method\":\"launchApp\",\"params\":{}}\n")
            .unwrap();
        let mut response = String::new();
        BufReader::new(&host).read_line(&mut response).unwrap();
        let value: Value = serde_json::from_str(&response).unwrap();
        assert_eq!(value["id"], "launch");
        assert_eq!(value["result"]["handle"], "launched", "{value}");
        assert!(value.get("error").is_none(), "{value}");
        drop(host);
        thread.join().unwrap().unwrap();
    }
}
