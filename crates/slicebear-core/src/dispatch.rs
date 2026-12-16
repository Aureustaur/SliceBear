//! Phase 2 dispatch: copy finished G-code to a watched folder or upload it to Moonraker
//! or OctoPrint.
//!
//! Dispatch is opt-in (`slicebear slice --dispatch`), so an offline slice never opens a
//! socket. API keys are read from the environment and are never written to TOML, G-code or
//! diagnostics. The HTTP client uses a short timeout and verifies every response status.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::config::{MachineProfile, Network};
use crate::error::{Error, Result};

/// What the printer says it is doing. `state` is the firmware's own word and
/// `progress` runs 0 to 1.
#[derive(Debug, Clone, PartialEq)]
pub struct PrinterStatus {
    pub state: String,
    pub job: Option<String>,
    pub progress: Option<f64>,
}

/// Ask the printer what it is doing. `Ok(None)` when the transport has no live
/// state, such as a local folder export.
pub fn status(profile: &MachineProfile) -> Result<Option<PrinterStatus>> {
    let Some(network) = profile.network.as_ref() else {
        return Ok(None);
    };
    let agent = agent();
    let key = api_key(profile, network);
    match network.protocol.as_str() {
        "local_export" => Ok(None),
        "moonraker" => {
            let base = base_url(network)?;
            let url = format!("{base}/printer/objects/query?print_stats&virtual_sdcard");
            let body = get_text(&agent, &url, key.as_deref())
                .map_err(|error| dispatch_error("Moonraker status", *error))?;
            let json: serde_json::Value = serde_json::from_str(&body).map_err(|error| {
                Error::dispatch(format!("Moonraker status was not JSON: {error}"))
            })?;
            let stats = &json["result"]["status"]["print_stats"];
            Ok(Some(PrinterStatus {
                state: stats["state"].as_str().unwrap_or("unknown").to_string(),
                job: stats["filename"]
                    .as_str()
                    .filter(|name| !name.is_empty())
                    .map(str::to_string),
                progress: json["result"]["status"]["virtual_sdcard"]["progress"].as_f64(),
            }))
        }
        "octoprint" => {
            let base = base_url(network)?;
            let url = format!("{base}/api/job");
            let body = get_text(&agent, &url, key.as_deref())
                .map_err(|error| dispatch_error("OctoPrint status", *error))?;
            let json: serde_json::Value = serde_json::from_str(&body).map_err(|error| {
                Error::dispatch(format!("OctoPrint status was not JSON: {error}"))
            })?;
            Ok(Some(PrinterStatus {
                state: json["state"]
                    .as_str()
                    .unwrap_or("unknown")
                    .to_ascii_lowercase(),
                job: json["job"]["file"]["name"].as_str().map(str::to_string),
                progress: json["progress"]["completion"]
                    .as_f64()
                    .map(|pct| pct / 100.0),
            }))
        }
        other => Err(Error::dispatch(format!(
            "unsupported network protocol '{other}'"
        ))),
    }
}

/// How a tracked sent print ended, as reported by the printer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrintOutcome {
    Completed,
    Stopped(String),
    TimedOut,
}

/// What a successful dispatch did. The target is safe to print: it never contains an API
/// key or request body.
#[derive(Debug, Clone)]
pub struct DispatchReport {
    pub protocol: String,
    pub target: String,
    pub filename: String,
    pub started: bool,
    pub woke: bool,
}

/// Send the finished program through the profile's `[network]` transport.
pub fn send(profile: &MachineProfile, gcode: &str, output: &Path) -> Result<DispatchReport> {
    let network = profile.network.as_ref().ok_or_else(|| {
        Error::config(format!(
            "[network] is required for dispatch on machine '{}'",
            profile.machine.id
        ))
    })?;
    let filename = output
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| Error::config("the output path has no usable file name"))?
        .to_string();

    match network.protocol.as_str() {
        "local_export" => send_local(network, gcode, &filename),
        "moonraker" => send_moonraker(profile, network, gcode, &filename),
        "octoprint" => send_octoprint(profile, network, gcode, &filename),
        other => Err(Error::dispatch(format!(
            "unsupported network protocol '{other}'"
        ))),
    }
}

fn send_local(network: &Network, gcode: &str, filename: &str) -> Result<DispatchReport> {
    let directory = network
        .output_dir
        .as_deref()
        .map(str::trim)
        .filter(|directory| !directory.is_empty())
        .ok_or_else(|| Error::config("network.output_dir must not be blank for local_export"))?;
    let directory = PathBuf::from(directory);
    std::fs::create_dir_all(&directory).map_err(|error| Error::io(directory.display(), error))?;
    let target = directory.join(filename);
    std::fs::write(&target, gcode).map_err(|error| Error::io(target.display(), error))?;
    Ok(DispatchReport {
        protocol: "local_export".to_string(),
        target: target.display().to_string(),
        filename: filename.to_string(),
        started: false,
        woke: false,
    })
}

fn send_moonraker(
    profile: &MachineProfile,
    network: &Network,
    gcode: &str,
    filename: &str,
) -> Result<DispatchReport> {
    let base = base_url(network)?;
    let key = api_key(profile, network);
    let agent = agent();
    let mut woke = false;

    if network.wake_on_upload {
        if let Some(device) = network
            .power_device
            .as_deref()
            .map(str::trim)
            .filter(|device| !device.is_empty())
        {
            let url = format!(
                "{base}/machine/device_power/device?device={}&action=on",
                url_encode(device)
            );
            post_text(
                &agent,
                &url,
                b"",
                "application/octet-stream",
                key.as_deref(),
            )
            .map_err(|error| dispatch_error("Moonraker wake", *error))?;
            woke = true;
        }
    }

    let (content_type, body) = multipart(&[("root", "gcodes")], filename, gcode.as_bytes());
    let url = format!("{base}/server/files/upload");
    let response = post_text(&agent, &url, &body, &content_type, key.as_deref())
        .map_err(|error| dispatch_error("Moonraker upload", *error))?;
    let _ = response;

    let mut started = false;
    if network.auto_start_print {
        wait_for_klipper_ready(&agent, &base, key.as_deref(), Duration::from_secs(35))?;
        let url = format!(
            "{base}/printer/print/start?filename={}",
            url_encode(filename)
        );
        post_text(
            &agent,
            &url,
            b"",
            "application/octet-stream",
            key.as_deref(),
        )
        .map_err(|error| dispatch_error("Moonraker start", *error))?;
        started = true;
    }

    Ok(DispatchReport {
        protocol: "moonraker".to_string(),
        target: base,
        filename: filename.to_string(),
        started,
        woke,
    })
}

fn wait_for_klipper_ready(
    agent: &ureq::Agent,
    base: &str,
    api_key: Option<&str>,
    timeout: Duration,
) -> Result<()> {
    let url = format!("{base}/printer/info");
    let deadline = std::time::Instant::now() + timeout;
    let mut last_state = String::from("unreachable");

    loop {
        if let Ok(body) = get_text(agent, &url, api_key) {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&body) {
                if let Some(state) = json["result"]["state"].as_str() {
                    if state == "ready" {
                        return Ok(());
                    }
                    last_state = state.to_string();
                }
            }
        }
        if std::time::Instant::now() >= deadline {
            return Err(Error::dispatch(format!(
                "Moonraker did not reach Klipper ready state within {}s (last state: {last_state})",
                timeout.as_secs()
            )));
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn send_octoprint(
    profile: &MachineProfile,
    network: &Network,
    gcode: &str,
    filename: &str,
) -> Result<DispatchReport> {
    let base = base_url(network)?;
    let key = api_key(profile, network);
    let agent = agent();
    let mut woke = false;

    if network.wake_on_upload {
        let url = format!("{base}/api/printer/command");
        post_text(
            &agent,
            &url,
            br#"{"command":"M80"}"#,
            "application/json",
            key.as_deref(),
        )
        .map_err(|error| dispatch_error("OctoPrint wake", *error))?;
        woke = true;
    }

    let flag = if network.auto_start_print {
        ("print", "true")
    } else {
        ("select", "true")
    };
    let (content_type, body) = multipart(&[flag], filename, gcode.as_bytes());
    let url = format!("{base}/api/files/local");
    post_text(&agent, &url, &body, &content_type, key.as_deref())
        .map_err(|error| dispatch_error("OctoPrint upload", *error))?;

    Ok(DispatchReport {
        protocol: "octoprint".to_string(),
        target: base,
        filename: filename.to_string(),
        started: network.auto_start_print,
        woke,
    })
}

/// Poll the printer until the named print completes, stops, or `timeout` passes.
///
/// Only Moonraker and OctoPrint have a live job state. The watch waits until the
/// named file is seen printing, so a stale `complete` or `operational` state from
/// an earlier print cannot finish a new job. Transient status errors are ignored.
pub fn wait_for_completion(
    profile: &MachineProfile,
    filename: &str,
    timeout: Duration,
) -> PrintOutcome {
    let Some(network) = profile.network.as_ref() else {
        return PrintOutcome::TimedOut;
    };
    if !matches!(network.protocol.as_str(), "moonraker" | "octoprint") {
        return PrintOutcome::TimedOut;
    }
    let protocol = network.protocol.clone();
    wait_for_completion_with(&protocol, filename, timeout, Duration::from_secs(5), || {
        status(profile)
    })
}

fn wait_for_completion_with<F>(
    protocol: &str,
    filename: &str,
    timeout: Duration,
    poll_interval: Duration,
    mut read: F,
) -> PrintOutcome
where
    F: FnMut() -> Result<Option<PrinterStatus>>,
{
    let deadline = std::time::Instant::now() + timeout;
    let mut seen_printing = false;
    loop {
        if let Ok(Some(status)) = read() {
            if let Some(outcome) = check_completion(protocol, &status, filename, &mut seen_printing)
            {
                return outcome;
            }
        }
        let now = std::time::Instant::now();
        if now >= deadline {
            return PrintOutcome::TimedOut;
        }
        let remaining = deadline.saturating_duration_since(now);
        std::thread::sleep(poll_interval.min(remaining));
    }
}

fn check_completion(
    protocol: &str,
    status: &PrinterStatus,
    filename: &str,
    seen_printing: &mut bool,
) -> Option<PrintOutcome> {
    let job_matches = status
        .job
        .as_deref()
        .is_some_and(|job| same_job_name(job, filename));
    let job_ok = job_matches || status.job.is_none();
    let state = status.state.to_ascii_lowercase();
    match protocol {
        "moonraker" => match state.as_str() {
            "printing" | "paused" if job_matches => {
                *seen_printing = true;
                None
            }
            "complete" if *seen_printing && job_ok => Some(PrintOutcome::Completed),
            "standby" | "error" | "cancelled" | "canceled" if *seen_printing && job_ok => {
                Some(PrintOutcome::Stopped(state))
            }
            _ => None,
        },
        "octoprint" => match state.as_str() {
            "printing" | "paused" | "starting" | "finishing" | "resuming" if job_matches => {
                *seen_printing = true;
                None
            }
            "operational" if *seen_printing && job_ok => {
                if status.progress.unwrap_or(0.0) >= 0.99 {
                    Some(PrintOutcome::Completed)
                } else {
                    Some(PrintOutcome::Stopped("interrupted".to_string()))
                }
            }
            "cancelling" | "cancelled" | "canceled" if *seen_printing => {
                Some(PrintOutcome::Stopped(state))
            }
            _ if *seen_printing
                && (state.starts_with("error") || state.contains("after error")) =>
            {
                Some(PrintOutcome::Stopped(state))
            }
            _ => None,
        },
        _ => None,
    }
}

fn same_job_name(reported: &str, expected: &str) -> bool {
    fn basename(path: &str) -> &str {
        path.rsplit(['/', '\\']).next().unwrap_or(path)
    }
    basename(reported.trim()).eq_ignore_ascii_case(basename(expected.trim()))
}

fn get_text(
    agent: &ureq::Agent,
    url: &str,
    api_key: Option<&str>,
) -> std::result::Result<String, Box<ureq::Error>> {
    let mut request = agent.get(url);
    if let Some(key) = api_key {
        request = request.set("X-Api-Key", key);
    }
    let response = request.call().map_err(Box::new)?;
    let status = response.status();
    if !(200..300).contains(&status) {
        return Err(Box::new(ureq::Error::Status(status, response)));
    }
    Ok(response.into_string().unwrap_or_default())
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        // Never carry an API key through a redirect to a different URL.
        .redirects(0)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .timeout_write(Duration::from_secs(30))
        .build()
}

fn post_text(
    agent: &ureq::Agent,
    url: &str,
    body: &[u8],
    content_type: &str,
    api_key: Option<&str>,
) -> std::result::Result<String, Box<ureq::Error>> {
    let mut request = agent.post(url).set("Content-Type", content_type);
    if let Some(key) = api_key {
        request = request.set("X-Api-Key", key);
    }
    // ureq returns `Error::Status` for a non-2xx response, so reaching this point means
    // the server accepted the request.
    let response = request.send_bytes(body).map_err(Box::new)?;
    // With redirects disabled, a 3xx response arrives as a successful transport result.
    // Treat anything outside 2xx as a failed dispatch rather than silently accepting a
    // redirect or an error page.
    let status = response.status();
    if !(200..300).contains(&status) {
        return Err(Box::new(ureq::Error::Status(status, response)));
    }
    Ok(response.into_string().unwrap_or_default())
}

fn dispatch_error(context: &str, error: ureq::Error) -> Error {
    match error {
        ureq::Error::Status(status, _) => {
            Error::dispatch(format!("{context} failed with HTTP {status}"))
        }
        ureq::Error::Transport(error) => Error::dispatch(format!("{context} failed: {error}")),
    }
}

fn base_url(network: &Network) -> Result<String> {
    let host = network
        .host
        .as_deref()
        .map(str::trim)
        .filter(|host| !host.is_empty())
        .ok_or_else(|| Error::config("network.host is required for an HTTP transport"))?;
    if !host.starts_with("http://") && !host.starts_with("https://") {
        return Err(Error::config(
            "network.host must start with http:// or https://",
        ));
    }
    let host = host.trim_end_matches('/');
    let Some(port) = network.port else {
        return Ok(host.to_string());
    };
    // A host may already carry a port (or an IPv6 literal); do not add a second colon.
    let after_scheme = host.split_once("://").map(|(_, rest)| rest).unwrap_or(host);
    let has_port = if after_scheme.starts_with('[') {
        after_scheme.contains("]:")
    } else {
        after_scheme.matches(':').count() == 1
    };
    if has_port {
        Ok(host.to_string())
    } else {
        Ok(format!("{host}:{port}"))
    }
}

/// Environment variable that holds the API key for this machine and transport. Bearpole
/// becomes `BEARPOLE_MOONRAKER_KEY`; 3DLS becomes `3DLS_OCTOPRINT_KEY`.
pub fn api_key_env(machine_id: &str, protocol: &str) -> String {
    let machine: String = machine_id
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    format!("{machine}_{}_KEY", protocol.to_ascii_uppercase())
}

fn api_key(profile: &MachineProfile, network: &Network) -> Option<String> {
    let env = api_key_env(&profile.machine.id, &network.protocol);
    std::env::var(env).ok().filter(|value| !value.is_empty())
}

fn multipart(fields: &[(&str, &str)], filename: &str, data: &[u8]) -> (String, Vec<u8>) {
    const BOUNDARY: &str = "----SliceBearFormBoundary7MA4YWxkTrZu0gW";
    let mut body = Vec::with_capacity(data.len() + 512);
    for (name, value) in fields {
        body.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
        );
        body.extend_from_slice(value.as_bytes());
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\n",
            filename.replace('"', "_")
        )
        .as_bytes(),
    );
    body.extend_from_slice(b"Content-Type: application/octet-stream\r\n\r\n");
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={BOUNDARY}"), body)
}

fn url_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn network(protocol: &str, host: &str, port: Option<u16>) -> Network {
        Network {
            protocol: protocol.to_string(),
            host: Some(host.to_string()),
            port,
            output_dir: None,
            wake_on_upload: false,
            auto_start_print: false,
            power_device: None,
        }
    }

    fn profile(id: &str, network: Network) -> MachineProfile {
        let mut profile =
            crate::config::load_machine(&crate::paths::config_file("3dls.toml")).unwrap();
        profile.machine.id = id.to_string();
        profile.network = Some(network);
        profile
    }

    #[test]
    fn local_export_copies_the_program() {
        let dir =
            std::env::temp_dir().join(format!("slicebear-dispatch-local-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let profile = profile(
            "test",
            Network {
                output_dir: Some(dir.display().to_string()),
                ..network("local_export", "", None)
            },
        );
        let report = send(&profile, "G28\n", Path::new("cube.gcode")).unwrap();
        assert_eq!(report.protocol, "local_export");
        assert!(report.target.ends_with("cube.gcode"));
        assert_eq!(std::fs::read_to_string(&report.target).unwrap(), "G28\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn env_names_match_the_documented_keys() {
        assert_eq!(
            api_key_env("bearpole", "moonraker"),
            "BEARPOLE_MOONRAKER_KEY"
        );
        assert_eq!(api_key_env("3dls", "octoprint"), "3DLS_OCTOPRINT_KEY");
    }

    #[test]
    fn base_url_adds_one_port_only() {
        assert_eq!(
            base_url(&network("moonraker", "http://bearpole.local", Some(7125))).unwrap(),
            "http://bearpole.local:7125"
        );
        assert_eq!(
            base_url(&network(
                "moonraker",
                "http://bearpole.local:7125/",
                Some(7125)
            ))
            .unwrap(),
            "http://bearpole.local:7125"
        );
    }

    #[test]
    fn url_encoding_escapes_the_filename() {
        assert_eq!(url_encode("cube one.gcode"), "cube%20one.gcode");
        assert_eq!(url_encode("a/b"), "a%2Fb");
    }

    fn read_request(stream: &mut std::net::TcpStream) -> String {
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut data = Vec::new();
        let mut buffer = [0u8; 16_384];
        loop {
            let size = stream.read(&mut buffer).unwrap();
            if size == 0 {
                break;
            }
            data.extend_from_slice(&buffer[..size]);
            if let Some(header_end) = data.windows(4).position(|word| word == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&data[..header_end]);
                let content_length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("Content-Length: "))
                    .and_then(|value| value.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if data.len() >= header_end + 4 + content_length {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&data).into_owned()
    }

    fn serve_once(response: &'static str) -> (String, std::thread::JoinHandle<String>) {
        serve_once_with(response, "{}")
    }

    fn serve_once_with(
        response: &'static str,
        body: &'static str,
    ) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_request(&mut stream);
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 {response}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .unwrap();
            request
        });
        (format!("http://{address}"), handle)
    }

    #[test]
    fn moonraker_upload_posts_multipart_and_starts() {
        let (base, handle) = serve_once("200 OK");
        let profile = profile(
            "bearpole",
            Network {
                auto_start_print: false,
                ..network("moonraker", &base, None)
            },
        );
        let report = send(&profile, "G28\n", Path::new("cube.gcode")).unwrap();
        let request = handle.join().unwrap();
        assert!(request.starts_with("POST /server/files/upload HTTP/1.1"));
        assert!(request.contains("multipart/form-data"));
        assert!(request.contains("name=\"file\"; filename=\"cube.gcode\""));
        assert_eq!(report.protocol, "moonraker");
        assert!(!report.started);
    }

    #[test]
    fn octoprint_upload_uses_its_own_endpoint() {
        let (base, handle) = serve_once("200 OK");
        let profile = profile(
            "3dls",
            Network {
                auto_start_print: false,
                ..network("octoprint", &base, None)
            },
        );
        let report = send(&profile, "G28\n", Path::new("cube.gcode")).unwrap();
        let request = handle.join().unwrap();
        assert!(request.starts_with("POST /api/files/local HTTP/1.1"));
        assert!(request.contains("name=\"select\""));
        assert_eq!(report.protocol, "octoprint");
        assert!(!report.started);
    }

    fn serve_many_with(
        responses: &[(&str, &str)],
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let owned: Vec<(String, String)> = responses
            .iter()
            .map(|(status, body)| ((*status).to_string(), (*body).to_string()))
            .collect();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::with_capacity(owned.len());
            for (status, body) in owned {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 4096];
                let n = std::io::Read::read(&mut stream, &mut buf).unwrap_or(0);
                seen.push(String::from_utf8_lossy(&buf[..n]).into_owned());
                let reply = format!(
                    "HTTP/1.1 {status}
Content-Type: application/json
Content-Length: {}
Connection: close

{body}",
                    body.len()
                );
                let _ = std::io::Write::write_all(&mut stream, reply.as_bytes());
            }
            seen
        });
        (format!("http://{addr}"), handle)
    }

    #[test]
    fn moonraker_wakes_and_starts_when_configured() {
        let (base, handle) = serve_many_with(&[
            ("200 OK", ""),
            ("200 OK", ""),
            ("200 OK", r#"{"result":{"state":"ready"}}"#),
            ("200 OK", ""),
        ]);
        let profile = profile(
            "bearpole",
            Network {
                wake_on_upload: true,
                auto_start_print: true,
                power_device: Some("Printer".to_string()),
                ..network("moonraker", &base, None)
            },
        );
        let report = send(
            &profile,
            "G28
",
            Path::new("cube one.gcode"),
        )
        .unwrap();
        let requests = handle.join().unwrap();
        assert_eq!(requests.len(), 4);
        assert!(requests[0]
            .starts_with("POST /machine/device_power/device?device=Printer&action=on HTTP/1.1"));
        assert!(requests[1].starts_with("POST /server/files/upload HTTP/1.1"));
        assert!(requests[2].starts_with("GET /printer/info HTTP/1.1"));
        assert!(
            requests[3].starts_with("POST /printer/print/start?filename=cube%20one.gcode HTTP/1.1")
        );
        assert!(report.woke);
        assert!(report.started);
    }

    #[test]
    fn octoprint_can_start_immediately() {
        let (base, handle) = serve_once("200 OK");
        let profile = profile(
            "3dls",
            Network {
                auto_start_print: true,
                ..network("octoprint", &base, None)
            },
        );
        let report = send(&profile, "G28\n", Path::new("cube.gcode")).unwrap();
        let request = handle.join().unwrap();
        assert!(request.contains("name=\"print\""));
        assert!(request.contains("true"));
        assert!(report.started);
    }

    #[test]
    fn moonraker_status_is_read_from_print_stats() {
        let (base, handle) = serve_once_with(
            "200 OK",
            r#"{"result":{"status":{"print_stats":{"state":"printing","filename":"cube.gcode"},"virtual_sdcard":{"progress":0.42}}}}"#,
        );
        let profile = profile("bearpole", network("moonraker", &base, None));
        let status = status(&profile).unwrap().unwrap();
        let request = handle.join().unwrap();
        assert!(
            request.starts_with("GET /printer/objects/query?print_stats&virtual_sdcard HTTP/1.1")
        );
        assert_eq!(status.state, "printing");
        assert_eq!(status.job.as_deref(), Some("cube.gcode"));
        assert!((status.progress.unwrap() - 0.42).abs() < 1e-9);
    }

    #[test]
    fn octoprint_status_is_read_from_the_job() {
        let (base, handle) = serve_once_with(
            "200 OK",
            r#"{"state":"Printing","job":{"file":{"name":"cube.gcode"}},"progress":{"completion":37.5}}"#,
        );
        let profile = profile("3dls", network("octoprint", &base, None));
        let status = status(&profile).unwrap().unwrap();
        let request = handle.join().unwrap();
        assert!(request.starts_with("GET /api/job HTTP/1.1"));
        assert_eq!(status.state, "printing");
        assert_eq!(status.job.as_deref(), Some("cube.gcode"));
        assert!((status.progress.unwrap() - 0.375).abs() < 1e-9);
    }

    #[test]
    fn a_local_folder_has_no_live_state() {
        let profile = profile(
            "test",
            Network {
                output_dir: Some("/tmp".to_string()),
                ..network("local_export", "", None)
            },
        );
        assert!(status(&profile).unwrap().is_none());
    }

    #[test]
    fn a_rejected_status_reports_the_http_status() {
        let (base, handle) = serve_once("401 Unauthorized");
        let profile = profile("3dls", network("octoprint", &base, None));
        let error = status(&profile).unwrap_err().to_string();
        let _ = handle.join().unwrap();
        assert!(error.contains("HTTP 401"), "{error}");
    }

    #[test]
    fn a_rejected_upload_reports_the_http_status() {
        let (base, handle) = serve_once("500 Internal Server Error");
        let profile = profile(
            "3dls",
            Network {
                auto_start_print: false,
                ..network("octoprint", &base, None)
            },
        );
        let error = send(&profile, "G28\n", Path::new("cube.gcode"))
            .unwrap_err()
            .to_string();
        let _ = handle.join().unwrap();
        assert!(error.contains("HTTP 500"), "{error}");
    }

    fn status_of(state: &str, job: Option<&str>, progress: Option<f64>) -> PrinterStatus {
        PrinterStatus {
            state: state.to_string(),
            job: job.map(str::to_string),
            progress,
        }
    }

    fn watch(
        protocol: &str,
        filename: &str,
        timeout: Duration,
        script: Vec<PrinterStatus>,
    ) -> PrintOutcome {
        let mut steps = script.into_iter();
        wait_for_completion_with(
            protocol,
            filename,
            timeout,
            Duration::from_millis(1),
            || Ok(steps.next()),
        )
    }

    #[test]
    fn waiting_for_a_moonraker_print_finishes_on_complete() {
        let outcome = watch(
            "moonraker",
            "cube.gcode",
            Duration::from_secs(1),
            vec![
                status_of("printing", Some("cube.gcode"), Some(0.5)),
                status_of("complete", Some("cube.gcode"), Some(1.0)),
            ],
        );
        assert_eq!(outcome, PrintOutcome::Completed);
    }

    #[test]
    fn waiting_for_a_queued_moonraker_print_needs_a_start_first() {
        let outcome = watch(
            "moonraker",
            "cube.gcode",
            Duration::from_secs(1),
            vec![
                status_of("standby", Some("cube.gcode"), None),
                status_of("printing", Some("cube.gcode"), Some(0.1)),
                status_of("complete", Some("cube.gcode"), Some(1.0)),
            ],
        );
        assert_eq!(outcome, PrintOutcome::Completed);
    }

    #[test]
    fn a_stale_complete_state_does_not_finish_a_job() {
        let outcome = watch(
            "moonraker",
            "cube.gcode",
            Duration::ZERO,
            vec![status_of("complete", Some("cube.gcode"), Some(1.0))],
        );
        assert_eq!(outcome, PrintOutcome::TimedOut);
    }

    #[test]
    fn waiting_for_an_octoprint_print_finishes_at_full_progress() {
        let outcome = watch(
            "octoprint",
            "cube.gcode",
            Duration::from_secs(1),
            vec![
                status_of("printing", Some("cube.gcode"), Some(0.4)),
                status_of("operational", Some("cube.gcode"), Some(1.0)),
            ],
        );
        assert_eq!(outcome, PrintOutcome::Completed);
    }

    #[test]
    fn an_octoprint_cancelled_print_stops_when_progress_resets() {
        let outcome = watch(
            "octoprint",
            "cube.gcode",
            Duration::from_secs(1),
            vec![
                status_of("printing", Some("cube.gcode"), Some(0.4)),
                status_of("operational", Some("cube.gcode"), None),
            ],
        );
        assert_eq!(outcome, PrintOutcome::Stopped("interrupted".to_string()));
    }

    #[test]
    fn an_octoprint_error_stops_the_watch() {
        let outcome = watch(
            "octoprint",
            "cube.gcode",
            Duration::from_secs(1),
            vec![
                status_of("printing", Some("cube.gcode"), Some(0.4)),
                status_of("Error: SerialException", Some("cube.gcode"), Some(0.4)),
            ],
        );
        assert_eq!(
            outcome,
            PrintOutcome::Stopped("error: serialexception".to_string())
        );
    }

    #[test]
    fn a_completed_print_with_another_name_is_ignored() {
        let outcome = watch(
            "moonraker",
            "cube.gcode",
            Duration::ZERO,
            vec![status_of("complete", Some("other.gcode"), Some(1.0))],
        );
        assert_eq!(outcome, PrintOutcome::TimedOut);
    }

    #[test]
    fn a_cancelled_print_stops_the_watch_without_completing() {
        let outcome = watch(
            "moonraker",
            "cube.gcode",
            Duration::from_secs(1),
            vec![
                status_of("printing", Some("cube.gcode"), Some(0.2)),
                status_of("cancelled", Some("cube.gcode"), Some(0.2)),
            ],
        );
        assert_eq!(outcome, PrintOutcome::Stopped("cancelled".to_string()));
    }

    #[test]
    fn a_redirect_is_not_followed_with_the_api_key() {
        let (base, handle) = serve_once("302 Found");
        let profile = profile(
            "bearpole",
            Network {
                auto_start_print: false,
                ..network("moonraker", &base, None)
            },
        );
        let error = send(&profile, "G28\n", Path::new("cube.gcode"))
            .unwrap_err()
            .to_string();
        let _ = handle.join().unwrap();
        assert!(error.contains("HTTP 302"), "{error}");
    }
}
