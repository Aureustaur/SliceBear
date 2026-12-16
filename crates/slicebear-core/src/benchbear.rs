//! BenchBear 3D Printing integration helpers.
//!
//! Print-job logging is opt-in and best effort. The caller sends machine output first,
//! then uses [`log_print_job`] to create a linked row in BenchBear. BenchBear IDs are
//! resolved from `GET /api/printing` so SliceBear's machine and spool identifiers map to
//! the numeric rows BenchBear stores.

use std::time::Duration;

use crate::error::{Error, Result};

/// One print send to record in BenchBear.
#[derive(Debug, Clone, PartialEq)]
pub struct PrintJobLog {
    /// Job title shown in BenchBear. The caller usually passes the G-code file name.
    pub title: String,
    /// Full path of the sent G-code file.
    pub file_path: String,
    /// SliceBear machine profile id, for example `bearpole`.
    pub machine_id: String,
    /// Active SliceBear spool id from `filament.toml`, when a spool is selected.
    pub spool_id: Option<u64>,
    /// Estimated filament mass in grams.
    pub grams_used: f64,
    /// Estimated print time in whole minutes.
    pub minutes: i64,
    /// True when the printer transport started the print immediately.
    pub started: bool,
}

/// The BenchBear job row created by [`log_print_job`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggedPrintJob {
    pub id: Option<i64>,
    pub title: String,
    pub status: String,
    pub machine_id: Option<i64>,
    pub spool_id: Option<i64>,
}

/// Create a BenchBear print job with `POST /api/printing/jobs`.
///
/// First reads `GET /api/printing` to map the SliceBear machine id and spool id to
/// BenchBear's numeric row ids. If either row is not synced yet, the job is still
/// created; the SliceBear ids stay in the notes so the job is not lost.
pub fn log_print_job(base_url: &str, job: &PrintJobLog) -> Result<LoggedPrintJob> {
    let base = normalize_base_url(base_url)?;
    let agent = agent();
    let (machine_db_id, spool_db_id) = resolve_ids(&agent, &base, job)?;

    let title = if job.title.trim().is_empty() {
        std::path::Path::new(&job.file_path)
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("SliceBear print")
            .to_string()
    } else {
        job.title.trim().to_string()
    };
    let status = if job.started { "printing" } else { "queued" };
    let grams = if job.grams_used.is_finite() {
        job.grams_used.max(0.0)
    } else {
        0.0
    };
    let mut notes = format!("SliceBear machine_id={}", job.machine_id.trim());
    if let Some(spool) = job.spool_id {
        notes.push_str(&format!("; slicebear_spool_id={spool}"));
    }
    if machine_db_id.is_none() {
        notes.push_str("; machine not linked in BenchBear");
    }
    if job.spool_id.is_some() && spool_db_id.is_none() {
        notes.push_str("; spool not linked in BenchBear");
    }

    let payload = serde_json::json!({
        "title": title,
        "kind": "gcode",
        "status": status,
        "file_path": job.file_path.trim(),
        "machine_id": machine_db_id,
        "spool_id": spool_db_id,
        "grams_used": grams,
        "minutes": job.minutes.max(0),
        "notes": notes,
    });
    let url = format!("{base}/api/printing/jobs");
    let response = post_json(&agent, &url, &payload, &base, "BenchBear job log")?;
    let parsed: serde_json::Value = serde_json::from_str(&response).unwrap_or_default();
    Ok(LoggedPrintJob {
        id: parsed["id"].as_i64(),
        title: parsed["title"].as_str().unwrap_or(&title).to_string(),
        status: parsed["status"].as_str().unwrap_or(status).to_string(),
        machine_id: parsed["machine_id"].as_i64().or(machine_db_id),
        spool_id: parsed["spool_id"].as_i64().or(spool_db_id),
    })
}

/// Mark a logged job done with `POST /api/printing/jobs/{id}/status`.
///
/// BenchBear deducts the linked spool once when the job first becomes done.
pub fn mark_print_job_done(base_url: &str, job_id: i64) -> Result<LoggedPrintJob> {
    let base = normalize_base_url(base_url)?;
    let agent = agent();
    let url = format!("{base}/api/printing/jobs/{job_id}/status");
    let payload = serde_json::json!({"status": "done"});
    let response = post_json(&agent, &url, &payload, &base, "BenchBear completion sync")?;
    let parsed: serde_json::Value = serde_json::from_str(&response).unwrap_or_default();
    Ok(LoggedPrintJob {
        id: parsed["id"].as_i64().or(Some(job_id)),
        title: parsed["title"].as_str().unwrap_or_default().to_string(),
        status: parsed["status"].as_str().unwrap_or("done").to_string(),
        machine_id: parsed["machine_id"].as_i64(),
        spool_id: parsed["spool_id"].as_i64(),
    })
}

fn resolve_ids(
    agent: &ureq::Agent,
    base: &str,
    job: &PrintJobLog,
) -> Result<(Option<i64>, Option<i64>)> {
    let url = format!("{base}/api/printing");
    let body = get_text(agent, &url, base)?;
    let json: serde_json::Value = serde_json::from_str(&body)
        .map_err(|error| Error::dispatch(format!("BenchBear overview was not JSON: {error}")))?;
    let machine_id = find_slicebear_id(&json["machines"], job.machine_id.trim());
    let spool_id = job.spool_id.and_then(|id| {
        let target = id.to_string();
        find_slicebear_id(&json["spools"], &target)
    });
    Ok((machine_id, spool_id))
}

fn find_slicebear_id(rows: &serde_json::Value, target: &str) -> Option<i64> {
    rows.as_array()?
        .iter()
        .find(|row| match row.get("slicebear_id") {
            Some(serde_json::Value::String(value)) => value.trim() == target,
            Some(serde_json::Value::Number(value)) => value.to_string() == target,
            _ => false,
        })
        .and_then(|row| row.get("id"))
        .and_then(serde_json::Value::as_i64)
}

fn normalize_base_url(base_url: &str) -> Result<String> {
    let base = base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err(Error::config("BenchBear URL must not be empty"));
    }
    if !base.starts_with("http://") && !base.starts_with("https://") {
        return Err(Error::config(
            "BenchBear URL must start with http:// or https://",
        ));
    }
    Ok(base.to_string())
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(2))
        .timeout_read(Duration::from_secs(4))
        .timeout_write(Duration::from_secs(4))
        .build()
}

fn get_text(agent: &ureq::Agent, url: &str, base: &str) -> Result<String> {
    let response = agent.get(url).call().map_err(|error| match error {
        ureq::Error::Status(code, _) => {
            Error::dispatch(format!("BenchBear overview failed with HTTP {code}"))
        }
        ureq::Error::Transport(_) => Error::dispatch(format!("BenchBear is offline at {base}")),
    })?;
    let status = response.status();
    if !(200..300).contains(&status) {
        return Err(Error::dispatch(format!(
            "BenchBear overview failed with HTTP {status}"
        )));
    }
    Ok(response.into_string().unwrap_or_default())
}

fn post_json(
    agent: &ureq::Agent,
    url: &str,
    payload: &serde_json::Value,
    base: &str,
    context: &str,
) -> Result<String> {
    let body = serde_json::to_vec(payload)
        .map_err(|error| Error::dispatch(format!("Cannot build {context}: {error}")))?;
    let response = agent
        .post(url)
        .set("Content-Type", "application/json")
        .send_bytes(&body)
        .map_err(|error| match error {
            ureq::Error::Status(code, response) => {
                let detail = response.into_string().unwrap_or_default();
                let detail = detail.trim();
                if detail.is_empty() {
                    Error::dispatch(format!("{context} failed with HTTP {code}"))
                } else {
                    Error::dispatch(format!("{context} failed with HTTP {code}: {detail}"))
                }
            }
            ureq::Error::Transport(_) => {
                Error::dispatch(format!("{context} failed: BenchBear is offline at {base}"))
            }
        })?;
    let status = response.status();
    if !(200..300).contains(&status) {
        return Err(Error::dispatch(format!(
            "{context} failed with HTTP {status}"
        )));
    }
    Ok(response.into_string().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn job(started: bool, spool_id: Option<u64>) -> PrintJobLog {
        PrintJobLog {
            title: "cube.gcode".to_string(),
            file_path: "/tmp/prints/cube.gcode".to_string(),
            machine_id: "bearpole".to_string(),
            spool_id,
            grams_used: 12.5,
            minutes: 7,
            started,
        }
    }

    fn read_request(stream: &mut std::net::TcpStream) -> String {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut data = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = stream.read(&mut buf).unwrap_or(0);
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n]);
            if let Some(pos) = data.windows(4).position(|window| window == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&data[..pos]);
                let content_length = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if data.len() >= pos + 4 + content_length {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&data).into_owned()
    }

    fn serve(responses: &[(&str, &str)]) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let owned: Vec<(String, String)> = responses
            .iter()
            .map(|(status, body)| ((*status).to_string(), (*body).to_string()))
            .collect();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (status, body) in owned {
                let (mut stream, _) = listener.accept().unwrap();
                seen.push(read_request(&mut stream));
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(reply.as_bytes()).unwrap();
            }
            seen
        });
        (format!("http://{addr}"), handle)
    }

    #[test]
    fn print_job_log_resolves_slicebear_ids_and_posts_a_linked_job() {
        let overview = r#"{
            "machines": [{"id": 9, "slicebear_id": "3dls"}, {"id": 4, "slicebear_id": "bearpole"}],
            "spools": [{"id": 2, "slicebear_id": "7"}, {"id": 5, "slicebear_id": "3"}]
        }"#;
        let created = r#"{"id": 41, "title": "cube.gcode", "status": "printing", "machine_id": 4, "spool_id": 5}"#;
        let (base, handle) = serve(&[("200 OK", overview), ("200 OK", created)]);
        let logged = log_print_job(&base, &job(true, Some(3))).unwrap();
        assert_eq!(logged.id, Some(41));
        assert_eq!(logged.status, "printing");
        assert_eq!(logged.machine_id, Some(4));
        assert_eq!(logged.spool_id, Some(5));

        let requests = handle.join().unwrap();
        assert!(
            requests[0].starts_with("GET /api/printing HTTP/1.1"),
            "{}",
            requests[0]
        );
        assert!(
            requests[1].starts_with("POST /api/printing/jobs HTTP/1.1"),
            "{}",
            requests[1]
        );
        let body = requests[1]
            .split_once("\r\n\r\n")
            .map(|(_, body)| body)
            .unwrap();
        let json: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(json["title"], "cube.gcode");
        assert_eq!(json["kind"], "gcode");
        assert_eq!(json["status"], "printing");
        assert_eq!(json["file_path"], "/tmp/prints/cube.gcode");
        assert_eq!(json["machine_id"], 4);
        assert_eq!(json["spool_id"], 5);
        assert_eq!(json["grams_used"], 12.5);
        assert_eq!(json["minutes"], 7);
        let notes = json["notes"].as_str().unwrap();
        assert!(notes.contains("bearpole"), "{notes}");
        assert!(notes.contains("slicebear_spool_id=3"), "{notes}");
    }

    #[test]
    fn print_job_log_still_creates_a_queued_job_when_rows_are_not_synced() {
        let (base, handle) = serve(&[
            ("200 OK", r#"{"machines": [], "spools": []}"#),
            ("200 OK", r#"{"id": 42}"#),
        ]);
        let logged = log_print_job(&base, &job(false, None)).unwrap();
        assert_eq!(logged.id, Some(42));
        assert_eq!(logged.status, "queued");
        let requests = handle.join().unwrap();
        let body = requests[1]
            .split_once("\r\n\r\n")
            .map(|(_, body)| body)
            .unwrap();
        let json: serde_json::Value = serde_json::from_str(body).unwrap();
        assert!(json["machine_id"].is_null());
        assert!(json["spool_id"].is_null());
        assert_eq!(json["status"], "queued");
        let notes = json["notes"].as_str().unwrap();
        assert!(notes.contains("bearpole"), "{notes}");
        assert!(notes.contains("machine not linked"), "{notes}");
    }

    #[test]
    fn print_job_log_reports_a_down_benchbear_without_panicking() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let error = log_print_job(&format!("http://{addr}"), &job(false, None))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("offline") || error.contains("failed"),
            "{error}"
        );
    }

    #[test]
    fn completion_sync_posts_done_and_reads_the_updated_job() {
        let (base, handle) = serve(&[(
            "200 OK",
            r#"{"id": 41, "title": "cube.gcode", "status": "done", "machine_id": 4, "spool_id": 5, "stock_deducted": true}"#,
        )]);
        let done = mark_print_job_done(&base, 41).unwrap();
        assert_eq!(done.id, Some(41));
        assert_eq!(done.status, "done");
        assert_eq!(done.spool_id, Some(5));

        let requests = handle.join().unwrap();
        assert!(
            requests[0].starts_with("POST /api/printing/jobs/41/status HTTP/1.1"),
            "{}",
            requests[0]
        );
        let body = requests[0]
            .split_once("\r\n\r\n")
            .map(|(_, body)| body)
            .unwrap();
        let json: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(json["status"], "done");
    }

    #[test]
    fn completion_sync_reports_http_errors_with_detail() {
        let (base, handle) = serve(&[("404 Not Found", r#"{"error":"Print job not found: 99"}"#)]);
        let error = mark_print_job_done(&base, 99).unwrap_err().to_string();
        assert!(error.contains("HTTP 404"), "{error}");
        assert!(error.contains("Print job not found"), "{error}");
        handle.join().unwrap();
    }

    #[test]
    fn print_job_log_reports_http_errors_with_detail() {
        let (base, handle) = serve(&[
            ("200 OK", r#"{"machines": [], "spools": []}"#),
            (
                "500 Internal Server Error",
                r#"{"error":"database locked"}"#,
            ),
        ]);
        let error = log_print_job(&base, &job(false, None))
            .unwrap_err()
            .to_string();
        assert!(error.contains("HTTP 500"), "{error}");
        assert!(error.contains("database locked"), "{error}");
        handle.join().unwrap();
    }
}
