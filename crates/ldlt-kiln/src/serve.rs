//! Minimal zero-dependency HTTP server for `kiln serve`.

use crate::replay::{parse_fixture_json, replay_fixture_data};
use crate::verify::verify_fixture;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};

/// Parsed HTTP request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub body: String,
}

/// HTTP response ready to be serialized over TCP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub status_text: &'static str,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl HttpResponse {
    fn ok_bytes(content_type: &'static str, body: Vec<u8>) -> Self {
        Self {
            status: 200,
            status_text: "OK",
            content_type,
            body,
        }
    }

    fn ok_html(body: String) -> Self {
        Self::ok_bytes("text/html; charset=utf-8", body.into_bytes())
    }

    fn ok_json(body: String) -> Self {
        Self::ok_bytes("application/json; charset=utf-8", body.into_bytes())
    }

    fn bad_request(msg: &str) -> Self {
        Self {
            status: 400,
            status_text: "Bad Request",
            content_type: "application/json; charset=utf-8",
            body: format!("{{\"error\":\"{}\"}}", escape_json(msg)).into_bytes(),
        }
    }

    fn not_found() -> Self {
        Self {
            status: 404,
            status_text: "Not Found",
            content_type: "application/json; charset=utf-8",
            body: b"{\"error\":\"not found\"}".to_vec(),
        }
    }

    /// Serialize to raw HTTP/1.1 response bytes.
    pub fn to_http_bytes(&self) -> Vec<u8> {
        let header = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.status,
            self.status_text,
            self.content_type,
            self.body.len()
        );
        let mut bytes = header.into_bytes();
        bytes.extend_from_slice(&self.body);
        bytes
    }
}

/// Start the blocking HTTP server on `127.0.0.1:<port>`.
pub fn serve(
    port: u16,
    fixtures_dir: &Path,
    web_dir: &Path,
    wasm_path: &Path,
) -> Result<(), String> {
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr).map_err(|e| format!("failed to bind {addr}: {e}"))?;
    println!("kiln serve listening on http://{addr}");

    for stream in listener.incoming() {
        match stream {
            Ok(mut conn) => {
                if let Err(e) = handle_connection(&mut conn, fixtures_dir, web_dir, wasm_path) {
                    eprintln!("connection error: {e}");
                }
            }
            Err(e) => eprintln!("accept error: {e}"),
        }
    }
    Ok(())
}

fn handle_connection(
    stream: &mut TcpStream,
    fixtures_dir: &Path,
    web_dir: &Path,
    wasm_path: &Path,
) -> Result<(), String> {
    let req = read_http_request(stream)?;
    let resp = handle_request(&req, fixtures_dir, web_dir, wasm_path);
    stream
        .write_all(&resp.to_http_bytes())
        .map_err(|e| format!("write error: {e}"))?;
    stream.flush().map_err(|e| format!("flush error: {e}"))
}

fn read_http_request(stream: &mut TcpStream) -> Result<HttpRequest, String> {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    reader
        .read_line(&mut request_line)
        .map_err(|e| format!("read request line: {e}"))?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("/").to_string();

    let mut content_length: usize = 0;
    loop {
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .map_err(|e| format!("read header: {e}"))?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse::<usize>().unwrap_or(0);
            }
        }
    }

    let mut body_buf = vec![0u8; content_length];
    if content_length > 0 {
        reader
            .read_exact(&mut body_buf)
            .map_err(|e| format!("read body: {e}"))?;
    }
    let body = String::from_utf8_lossy(&body_buf).to_string();
    Ok(HttpRequest { method, path, body })
}

/// Route and handle an HTTP request against `fixtures_dir`, `web_dir`, and `wasm_path`.
pub fn handle_request(
    req: &HttpRequest,
    fixtures_dir: &Path,
    web_dir: &Path,
    wasm_path: &Path,
) -> HttpResponse {
    let path = req.path.split('?').next().unwrap_or(&req.path);
    match (req.method.as_str(), path) {
        ("GET", "/") => {
            let index_path = web_dir.join("index.html");
            if let Ok(bytes) = fs::read(&index_path) {
                HttpResponse::ok_bytes("text/html; charset=utf-8", bytes)
            } else {
                HttpResponse::ok_html(INDEX_HTML.to_string())
            }
        }
        ("GET", "/ldlt_brix_web.wasm") => match fs::read(wasm_path) {
            Ok(bytes) => HttpResponse::ok_bytes("application/wasm", bytes),
            Err(_) => HttpResponse::not_found(),
        },
        ("GET", "/api/scenarios") => handle_scenarios(fixtures_dir),
        ("POST", "/api/replay") => handle_replay(&req.body, fixtures_dir),
        ("POST", "/api/verify") => handle_verify(&req.body, fixtures_dir),
        ("GET", rel) => serve_static_file(web_dir, rel),
        _ => HttpResponse::not_found(),
    }
}

fn serve_static_file(web_dir: &Path, req_path: &str) -> HttpResponse {
    let rel = req_path.trim_start_matches('/');
    if rel.is_empty() || rel.contains("..") || rel.contains('\\') {
        return HttpResponse::not_found();
    }
    let file_path = web_dir.join(rel);
    let Ok(bytes) = fs::read(&file_path) else {
        return HttpResponse::not_found();
    };
    let content_type = match file_path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "application/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        _ => "application/octet-stream",
    };
    HttpResponse::ok_bytes(content_type, bytes)
}

fn handle_scenarios(fixtures_dir: &Path) -> HttpResponse {
    let mut scenarios = Vec::new();
    if let Ok(entries) = fs::read_dir(fixtures_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    scenarios.push(format!("\"{}\"", escape_json(name)));
                }
            }
        }
    }
    scenarios.sort();
    HttpResponse::ok_json(format!("{{\"scenarios\":[{}]}}", scenarios.join(",")))
}

fn handle_replay(body: &str, fixtures_dir: &Path) -> HttpResponse {
    let Some(scenario) = extract_json_string(body, "scenario") else {
        return HttpResponse::bad_request("missing 'scenario' field");
    };
    let perturb_step = extract_json_usize(body, "perturb_step");

    let fixture_path = match resolve_fixture_path(fixtures_dir, &scenario) {
        Ok(p) => p,
        Err(msg) => return HttpResponse::bad_request(&msg),
    };
    let content = match fs::read_to_string(&fixture_path) {
        Ok(c) => c,
        Err(e) => return HttpResponse::bad_request(&format!("failed to read fixture: {e}")),
    };
    let mut fixture = match parse_fixture_json(&content) {
        Ok(f) => f,
        Err(e) => return HttpResponse::bad_request(&e),
    };

    if let Some(step) = perturb_step {
        if step < fixture.expected_digests.len() {
            fixture.expected_digests[step] = "0000000000000000".to_string();
        }
    }

    match replay_fixture_data(&fixture) {
        Ok(report) => {
            for (idx, digest) in report.step_digests.iter().enumerate() {
                if let Some(expected) = fixture.expected_digests.get(idx) {
                    if digest != expected {
                        return HttpResponse::ok_json(format!(
                            "{{\"status\":\"divergence\",\"error\":\"digest mismatch at step {idx}: expected {expected}, got {digest}\",\"report\":{}}}",
                            report.to_json()
                        ));
                    }
                }
            }
            HttpResponse::ok_json(format!(
                "{{\"status\":\"ok\",\"report\":{}}}",
                report.to_json()
            ))
        }
        Err(err) => HttpResponse::ok_json(format!(
            "{{\"status\":\"divergence\",\"error\":\"{}\"}}",
            escape_json(&err)
        )),
    }
}

fn handle_verify(body: &str, fixtures_dir: &Path) -> HttpResponse {
    let Some(scenario) = extract_json_string(body, "scenario") else {
        return HttpResponse::bad_request("missing 'scenario' field");
    };
    let perturb_step = extract_json_usize(body, "perturb_step");

    let fixture_path = match resolve_fixture_path(fixtures_dir, &scenario) {
        Ok(p) => p,
        Err(msg) => return HttpResponse::bad_request(&msg),
    };
    let content = match fs::read_to_string(&fixture_path) {
        Ok(c) => c,
        Err(e) => return HttpResponse::bad_request(&format!("failed to read fixture: {e}")),
    };
    let mut fixture = match parse_fixture_json(&content) {
        Ok(f) => f,
        Err(e) => return HttpResponse::bad_request(&e),
    };

    if let Some(step) = perturb_step {
        if step < fixture.expected_digests.len() {
            fixture.expected_digests[step] = "0000000000000000".to_string();
        }
    }

    let targets = vec!["native".to_string(), "wasm".to_string()];
    match verify_fixture(&fixture, &targets) {
        Ok(report) => HttpResponse::ok_json(format!(
            "{{\"status\":\"ok\",\"report\":{}}}",
            report.to_json()
        )),
        Err(mismatch) => HttpResponse::ok_json(format!(
            "{{\"status\":\"divergence\",\"mismatch\":{}}}",
            mismatch.to_json()
        )),
    }
}

fn resolve_fixture_path(fixtures_dir: &Path, scenario: &str) -> Result<PathBuf, String> {
    if scenario.contains('/') || scenario.contains('\\') || scenario.contains("..") {
        return Err("invalid scenario name".to_string());
    }
    Ok(fixtures_dir.join(scenario))
}

fn extract_json_string(json: &str, key: &str) -> Option<String> {
    let pattern = format!("\"{key}\"");
    let idx = json.find(&pattern)?;
    let rest = &json[idx + pattern.len()..];
    let colon = rest.find(':')?;
    let after_colon = rest[colon + 1..].trim_start();
    let after_quote = after_colon.strip_prefix('"')?;
    let end = after_quote.find('"')?;
    Some(after_quote[..end].to_string())
}

fn extract_json_usize(json: &str, key: &str) -> Option<usize> {
    let pattern = format!("\"{key}\"");
    let idx = json.find(&pattern)?;
    let rest = &json[idx + pattern.len()..];
    let colon = rest.find(':')?;
    let after_colon = rest[colon + 1..].trim_start();
    let digits: String = after_colon
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<usize>().ok()
    }
}

fn escape_json(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

const INDEX_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Lodolite Kiln — Determinism &amp; Verification</title>
  <style>
    body { font-family: system-ui, -apple-system, sans-serif; max-width: 820px; margin: 2rem auto; padding: 0 1rem; color: #1a1a1a; background: #fafafa; }
    h1 { font-size: 1.4rem; margin-bottom: 0.25rem; }
    .sub { color: #555; margin-bottom: 1.5rem; font-size: 0.9rem; }
    .card { background: #fff; border: 1px solid #ddd; border-radius: 6px; padding: 1rem 1.25rem; margin-bottom: 1rem; }
    label { font-weight: 600; font-size: 0.9rem; margin-right: 0.5rem; }
    select, input[type="number"] { padding: 0.35rem 0.5rem; border: 1px solid #ccc; border-radius: 4px; font-size: 0.9rem; }
    button { padding: 0.45rem 0.9rem; border: 1px solid #222; background: #222; color: #fff; border-radius: 4px; cursor: pointer; font-size: 0.9rem; margin-right: 0.5rem; }
    button.secondary { background: #fff; color: #222; }
    button:hover { opacity: 0.88; }
    .controls { display: flex; flex-wrap: wrap; gap: 0.75rem; align-items: center; }
    .badge { display: inline-block; padding: 0.2rem 0.55rem; border-radius: 4px; font-weight: 600; font-size: 0.85rem; }
    .badge.ok { background: #e6f4ea; color: #137333; }
    .badge.err { background: #fce8e6; color: #c5221f; }
    table { width: 100%; border-collapse: collapse; margin-top: 0.75rem; font-size: 0.88rem; }
    th, td { text-align: left; padding: 0.45rem 0.6rem; border-bottom: 1px solid #eee; font-family: ui-monospace, monospace; }
    th { font-family: system-ui, sans-serif; color: #555; }
    pre { background: #f4f4f4; padding: 0.75rem; border-radius: 4px; overflow-x: auto; font-size: 0.82rem; }
  </style>
</head>
<body>
  <h1>Lodolite Kiln</h1>
  <div class="sub">Deterministic simulation replay &amp; cross-target verification</div>

  <div class="card">
    <div class="controls">
      <div>
        <label for="scenario">Scenario:</label>
        <select id="scenario"></select>
      </div>
      <div>
        <label for="perturb">Perturb Step (optional):</label>
        <input id="perturb" type="number" min="0" placeholder="none" style="width: 5rem;" />
      </div>
      <div>
        <button onclick="runAction('replay')">Run Replay</button>
        <button class="secondary" onclick="runAction('verify')">Run Verify</button>
      </div>
    </div>
  </div>

  <div id="output" class="card" style="display:none;"></div>

  <script>
    async function loadScenarios() {
      const res = await fetch('/api/scenarios');
      const data = await res.json();
      const sel = document.getElementById('scenario');
      sel.innerHTML = '';
      for (const s of data.scenarios) {
        const opt = document.createElement('option');
        opt.value = s;
        opt.textContent = s;
        sel.appendChild(opt);
      }
    }

    async function runAction(kind) {
      const scenario = document.getElementById('scenario').value;
      const perturbVal = document.getElementById('perturb').value.trim();
      const payload = { scenario };
      if (perturbVal !== '') {
        payload.perturb_step = parseInt(perturbVal, 10);
      }
      const res = await fetch('/api/' + kind, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload)
      });
      const data = await res.json();
      renderResult(kind, data);
    }

    function renderResult(kind, data) {
      const out = document.getElementById('output');
      out.style.display = 'block';
      const ok = data.status === 'ok';
      let html = `<div><span class="badge ${ok ? 'ok' : 'err'}">${ok ? 'PASS' : 'DIVERGENCE'}</span> <strong>${kind.toUpperCase()}</strong></div>`;
      if (ok && data.report && data.report.step_digests) {
        html += `<table><thead><tr><th>Step</th><th>Canonical State Digest</th></tr></thead><tbody>`;
        data.report.step_digests.forEach((d, idx) => {
          html += `<tr><td>${idx}</td><td>${d}</td></tr>`;
        });
        html += `</tbody></table>`;
      } else if (ok && data.report) {
        html += `<p>Targets: ${(data.report.targets || []).join(', ')} &mdash; Steps: ${data.report.steps_verified} &mdash; Final Digest: <code>${data.report.final_digest}</code></p>`;
      }
      html += `<pre>${JSON.stringify(data, null, 2)}</pre>`;
      out.innerHTML = html;
    }

    loadScenarios();
  </script>
</body>
</html>
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn fixtures_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("fixtures")
    }

    fn body_str(resp: &HttpResponse) -> String {
        String::from_utf8_lossy(&resp.body).to_string()
    }

    #[test]
    fn routes_get_index_and_scenarios() {
        let dir = fixtures_dir();
        let missing = PathBuf::from("/nonexistent/web");
        let missing_wasm = PathBuf::from("/nonexistent/ldlt_brix_web.wasm");
        let index_resp = handle_request(
            &HttpRequest {
                method: "GET".to_string(),
                path: "/".to_string(),
                body: String::new(),
            },
            &dir,
            &missing,
            &missing_wasm,
        );
        assert_eq!(index_resp.status, 200);
        assert!(body_str(&index_resp).contains("Lodolite Kiln"));

        let scenarios_resp = handle_request(
            &HttpRequest {
                method: "GET".to_string(),
                path: "/api/scenarios".to_string(),
                body: String::new(),
            },
            &dir,
            &missing,
            &missing_wasm,
        );
        assert_eq!(scenarios_resp.status, 200);
        assert!(body_str(&scenarios_resp).contains("checkers-opening.json"));
    }

    #[test]
    fn routes_post_replay_and_perturb_divergence() {
        let dir = fixtures_dir();
        let missing = PathBuf::from("/nonexistent/web");
        let missing_wasm = PathBuf::from("/nonexistent/ldlt_brix_web.wasm");
        let ok_resp = handle_request(
            &HttpRequest {
                method: "POST".to_string(),
                path: "/api/replay".to_string(),
                body: r#"{"scenario":"checkers-opening.json","targets":["native"]}"#.to_string(),
            },
            &dir,
            &missing,
            &missing_wasm,
        );
        assert_eq!(ok_resp.status, 200);
        assert!(body_str(&ok_resp).contains("\"status\":\"ok\""));

        let div_resp = handle_request(
            &HttpRequest {
                method: "POST".to_string(),
                path: "/api/replay".to_string(),
                body: r#"{"scenario":"checkers-opening.json","perturb_step":1}"#.to_string(),
            },
            &dir,
            &missing,
            &missing_wasm,
        );
        assert_eq!(div_resp.status, 200);
        assert!(body_str(&div_resp).contains("\"status\":\"divergence\""));
    }

    #[test]
    #[ignore = "requires prebuilt ldlt_brix_web.wasm"]
    fn routes_post_verify_and_404() {
        let dir = fixtures_dir();
        let missing = PathBuf::from("/nonexistent/web");
        let missing_wasm = PathBuf::from("/nonexistent/ldlt_brix_web.wasm");
        let verify_resp = handle_request(
            &HttpRequest {
                method: "POST".to_string(),
                path: "/api/verify".to_string(),
                body: r#"{"scenario":"checkers-opening.json","targets":["native"]}"#.to_string(),
            },
            &dir,
            &missing,
            &missing_wasm,
        );
        assert_eq!(verify_resp.status, 200);
        assert!(body_str(&verify_resp).contains("\"status\":\"ok\""));

        let not_found = handle_request(
            &HttpRequest {
                method: "GET".to_string(),
                path: "/unknown".to_string(),
                body: String::new(),
            },
            &dir,
            &missing,
            &missing_wasm,
        );
        assert_eq!(not_found.status, 404);
    }

    #[test]
    fn serves_static_web_and_wasm_with_content_types() {
        let dir = fixtures_dir();
        let tmp = std::env::temp_dir().join("ldlt_kiln_serve_test");
        let _ = fs::create_dir_all(&tmp);
        fs::write(tmp.join("index.html"), b"<html>hello</html>").unwrap();
        fs::write(tmp.join("host.js"), b"console.log('hi');").unwrap();
        let wasm_file = tmp.join("app.wasm");
        fs::write(&wasm_file, b"\0asm\x01\0\0\0").unwrap();

        let idx = handle_request(
            &HttpRequest {
                method: "GET".to_string(),
                path: "/".to_string(),
                body: String::new(),
            },
            &dir,
            &tmp,
            &wasm_file,
        );
        assert_eq!(idx.status, 200);
        assert_eq!(idx.content_type, "text/html; charset=utf-8");
        assert_eq!(body_str(&idx), "<html>hello</html>");

        let js = handle_request(
            &HttpRequest {
                method: "GET".to_string(),
                path: "/host.js".to_string(),
                body: String::new(),
            },
            &dir,
            &tmp,
            &wasm_file,
        );
        assert_eq!(js.status, 200);
        assert_eq!(js.content_type, "application/javascript; charset=utf-8");

        let wasm = handle_request(
            &HttpRequest {
                method: "GET".to_string(),
                path: "/ldlt_brix_web.wasm".to_string(),
                body: String::new(),
            },
            &dir,
            &tmp,
            &wasm_file,
        );
        assert_eq!(wasm.status, 200);
        assert_eq!(wasm.content_type, "application/wasm");
        assert_eq!(wasm.body, b"\0asm\x01\0\0\0");

        let _ = fs::remove_dir_all(&tmp);
    }
}
