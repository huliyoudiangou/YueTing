use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::logging;

pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{:02X}", byte)),
        }
    }
    out
}

fn url_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&input[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        let mut kv = pair.splitn(2, '=');
        let k = kv.next().unwrap_or("");
        if k == key {
            return Some(url_decode(kv.next().unwrap_or("")));
        }
    }
    None
}

pub struct LocalServer {
    pub port: u16,
    geetest_tx: Arc<Mutex<Option<std::sync::mpsc::Sender<Value>>>>,
}

impl LocalServer {
    pub fn start() -> Arc<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local loopback server");
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
        let server = Arc::new(Self {
            port,
            geetest_tx: Arc::new(Mutex::new(None)),
        });
        let weak = Arc::downgrade(&server);
        std::thread::Builder::new()
            .name("local-http-accept".into())
            .spawn(move || {
                for incoming in listener.incoming() {
                    match incoming {
                        Ok(stream) => {
                            if let Some(server) = weak.upgrade() {
                                std::thread::spawn(move || handle_conn(stream, server));
                            }
                        }
                        Err(e) => {
                            logging::warn("local", &format!("accept error: {}", e));
                            std::thread::sleep(Duration::from_millis(50));
                        }
                    }
                }
            })
            .ok();
        logging::info(
            "local",
            &format!("loopback media/geetest server on 127.0.0.1:{}", port),
        );
        server
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn stream_url(&self, remote: &str) -> String {
        format!("{}/stream?u={}", self.base_url(), url_encode(remote))
    }

    pub fn local_file_url(&self, path: &str) -> String {
        format!("{}/local?p={}", self.base_url(), url_encode(path))
    }

    pub fn geetest_url(&self, captcha_id: &str) -> String {
        format!("{}/geetest?id={}", self.base_url(), url_encode(captcha_id))
    }

    pub fn set_geetest_sender(&self, sender: Option<std::sync::mpsc::Sender<Value>>) {
        if let Ok(mut g) = self.geetest_tx.lock() {
            *g = sender;
        }
    }
}

fn write_response_head(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    extra_headers: &[(&str, &str)],
) -> std::io::Result<()> {
    let mut head = format!("HTTP/1.1 {} {}\r\n", status, reason);
    for (k, v) in extra_headers {
        head.push_str(k);
        head.push_str(": ");
        head.push_str(v);
        head.push_str("\r\n");
    }
    head.push_str("Connection: close\r\n\r\n");
    stream.write_all(head.as_bytes())?;
    stream.flush()
}

fn write_simple(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let len = body.len().to_string();
    write_response_head(
        stream,
        status,
        reason,
        &[
            ("Content-Type", content_type),
            ("Content-Length", &len),
            ("Access-Control-Allow-Origin", "*"),
            ("Cache-Control", "no-store"),
        ],
    )?;
    stream.write_all(body)?;
    stream.flush()
}

fn handle_conn(stream: TcpStream, server: Arc<LocalServer>) {
    let _ = stream.set_nodelay(true);
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });
    let mut out = stream;
    let mut first_line = String::new();
    if reader.read_line(&mut first_line).is_err() || first_line.is_empty() {
        return;
    }
    let parts: Vec<&str> = first_line.trim().split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0].to_string();
    let target = parts[1].to_string();

    let mut content_length: usize = 0;
    let mut range_header: Option<String> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() || line == "\r\n" || line == "\n" || line.is_empty()
        {
            break;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("content-length:") {
            content_length = line[15..].trim().parse().unwrap_or(0);
        } else if lower.starts_with("range:") {
            range_header = Some(line[6..].trim().to_string());
        }
    }

    let (path, query) = target.split_once('?').unwrap_or((target.as_str(), ""));
    match (method.as_str(), path) {
        ("POST", "/geetest-callback") => {
            let mut buf = vec![0u8; content_length.min(65536)];
            if reader.read_exact(&mut buf).is_ok() {
                if let Ok(val) = serde_json::from_slice::<Value>(&buf) {
                    if let Ok(mut guard) = server.geetest_tx.lock() {
                        if let Some(tx) = guard.take() {
                            let _ = tx.send(val);
                        }
                    }
                }
            }
            let _ = write_simple(&mut out, 200, "OK", "application/json", b"{\"ok\":true}");
        }
        ("GET", "/geetest") => {
            let id = query_param(query, "id").unwrap_or_default();
            let html = geetest_html(&id);
            let _ = write_simple(
                &mut out,
                200,
                "OK",
                "text/html; charset=utf-8",
                html.as_bytes(),
            );
        }
        ("GET" | "HEAD", "/local") => {
            let p = query_param(query, "p").unwrap_or_default();
            serve_local_file(&mut out, &method, &p, range_header.as_deref());
        }
        ("GET" | "HEAD", "/stream") => {
            let u = query_param(query, "u").unwrap_or_default();
            serve_remote_stream(&mut out, &method, &u, range_header.as_deref());
        }
        _ => {
            let _ = write_simple(
                &mut out,
                404,
                "Not Found",
                "application/json",
                b"{\"error\":\"not found\"}",
            );
        }
    }
}

fn parse_range(range: Option<&str>, file_len: u64) -> Option<(u64, u64)> {
    let r = range?.trim().strip_prefix("bytes=")?;
    let first = r.split(',').next()?.trim();
    let (s, e) = first.split_once('-')?;
    let start: u64 = s.parse().ok()?;
    if file_len == 0 || start >= file_len {
        return None;
    }
    let end: u64 = if e.is_empty() {
        file_len - 1
    } else {
        e.parse::<u64>().ok()?.min(file_len - 1)
    };
    if end < start {
        None
    } else {
        Some((start, end))
    }
}

fn mime_for(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".mp3") {
        "audio/mpeg"
    } else if lower.ends_with(".flac") {
        "audio/flac"
    } else if lower.ends_with(".wav") {
        "audio/wav"
    } else if lower.ends_with(".ogg") {
        "audio/ogg"
    } else {
        "audio/mp4"
    }
}

fn serve_local_file(out: &mut TcpStream, method: &str, path: &str, range: Option<&str>) {
    let path_buf = PathBuf::from(path);
    let mut file = match std::fs::File::open(&path_buf) {
        Ok(f) => f,
        Err(_) => {
            let _ = write_simple(out, 404, "Not Found", "text/plain", b"file not found");
            return;
        }
    };
    let meta = match file.metadata() {
        Ok(m) => m,
        Err(_) => {
            let _ = write_simple(out, 500, "Error", "text/plain", b"err");
            return;
        }
    };
    let total = meta.len();
    if let Some((start, end)) = parse_range(range, total) {
        let len = end - start + 1;
        if file.seek(SeekFrom::Start(start)).is_err() {
            return;
        }
        let cl = len.to_string();
        let cr = format!("bytes {}-{}/{}", start, end, total);
        if write_response_head(
            out,
            206,
            "Partial Content",
            &[
                ("Content-Type", mime_for(path)),
                ("Content-Length", &cl),
                ("Content-Range", &cr),
                ("Accept-Ranges", "bytes"),
                ("Access-Control-Allow-Origin", "*"),
            ],
        )
        .is_err()
        {
            return;
        }
        if method != "HEAD" {
            copy_limited(out, &mut file, len);
        }
    } else {
        let cl = total.to_string();
        if write_response_head(
            out,
            200,
            "OK",
            &[
                ("Content-Type", mime_for(path)),
                ("Content-Length", &cl),
                ("Accept-Ranges", "bytes"),
                ("Access-Control-Allow-Origin", "*"),
            ],
        )
        .is_err()
        {
            return;
        }
        if method != "HEAD" {
            copy_limited(out, &mut file, total);
        }
    }
}

fn copy_limited(out: &mut TcpStream, reader: &mut dyn Read, mut remaining: u64) {
    let mut buf = vec![0u8; 65536];
    while remaining > 0 {
        let want = remaining.min(buf.len() as u64) as usize;
        match reader.read(&mut buf[..want]) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if out.write_all(&buf[..n]).is_err() {
                    break;
                }
                remaining -= n as u64;
            }
        }
    }
}

fn serve_remote_stream(out: &mut TcpStream, method: &str, url: &str, range: Option<&str>) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        let _ = write_simple(out, 400, "Bad Request", "text/plain", b"invalid url");
        return;
    }
    let client = match reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .build()
    {
        Ok(c) => c,
        Err(_) => return,
    };
    let mut req = if method == "HEAD" {
        client.head(url)
    } else {
        client.get(url)
    };
    req = req.header("Accept-Encoding", "identity");
    if let Some(r) = range {
        if r.starts_with("bytes=") {
            req = req.header("Range", r);
        }
    }
    match req.send() {
        Ok(mut resp) => {
            let status = resp.status().as_u16();
            let ctype = resp
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("audio/mp4")
                .to_string();
            let clen = resp
                .headers()
                .get("content-length")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            let crange = resp
                .headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            let mut headers: Vec<(&str, &str)> = vec![
                ("Content-Type", ctype.as_str()),
                ("Accept-Ranges", "bytes"),
                ("Access-Control-Allow-Origin", "*"),
                ("Cache-Control", "no-store"),
            ];
            if let Some(v) = clen.as_deref() {
                headers.push(("Content-Length", v));
            }
            if let Some(v) = crange.as_deref() {
                headers.push(("Content-Range", v));
            }
            let reason = if status == 206 {
                "Partial Content"
            } else {
                "OK"
            };
            if write_response_head(out, status, reason, &headers).is_err() {
                return;
            }
            if method != "HEAD" {
                let mut buf = vec![0u8; 65536];
                loop {
                    match resp.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if out.write_all(&buf[..n]).is_err() {
                                break;
                            }
                        }
                    }
                }
            }
        }
        Err(e) => {
            logging::warn("local", &format!("stream proxy error: {}", e));
            let _ = write_simple(out, 502, "Bad Gateway", "text/plain", b"upstream error");
        }
    }
}

fn geetest_html(captcha_id: &str) -> String {
    let escaped_id = serde_json::to_string(captcha_id).unwrap_or_else(|_| "\"\"".into());
    format!(
        r##"<!doctype html><html><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<style>
body{{margin:0;font:15px/1.5 -apple-system,"Microsoft YaHei",sans-serif;background:#f7f8fa;color:#222;display:flex;flex-direction:column;align-items:center;justify-content:flex-start;padding:28px 16px;box-sizing:border-box}}
h3{{margin:0 0 10px;font-weight:600}} p{{margin:0 0 16px;color:#666;font-size:13px}}
.btn{{margin-top:18px;border:none;border-radius:10px;padding:9px 22px;font-size:14px;background:#e8eaed;color:#333;cursor:pointer}}
</style></head>
<body>
<h3>安全验证</h3>
<p id="status">正在加载安全验证…</p>
<script src="https://static.geetest.com/v4/gt4.js"></script>
<script>
(function(){{
  var cid={id};
  var sent=false;
  function post(kind, payload){{
    fetch('/geetest-callback', {{ method:'POST', headers:{{'Content-Type':'application/json'}}, body: JSON.stringify(Object.assign({{_kind:kind}}, payload||{{}})) }});
  }}
  function fail(){{ document.getElementById('status').textContent='安全验证加载失败，请关闭窗口后重试'; if(!sent){{sent=true;post('error',{{}});}} }}
  function start(){{
    if(typeof initGeetest4!=='function'){{ fail(); return; }}
    initGeetest4({{captchaId:cid, product:'bind', language:'zho', protocol:'https://', onError:fail, offlineCb:fail}}, function(captcha){{
      captcha.onReady(function(){{
        document.getElementById('status').textContent='请完成下方滑块验证';
        captcha.showCaptcha();
      }}).onSuccess(function(){{
        var v=captcha.getValidate();
        if(!v){{ fail(); return; }}
        sent=true;
        post('success', {{captcha_id:cid, lot_number:v.lot_number, pass_token:v.pass_token, gen_time:v.gen_time, captcha_output:v.captcha_output}});
        document.getElementById('status').textContent='验证完成，正在登录…';
      }}).onClose(function(){{
        if(!sent){{ sent=true; post('close', {{}}); }}
      }}).onError(fail);
    }});
  }}
  if(document.readyState==='complete'){{ start(); }} else {{ window.addEventListener('load', start); }}
  document.getElementById('cancel').onclick=function(){{ if(!sent){{sent=true;post('close',{{}});}} }};
}})();
</script>
<button class="btn" id="cancel" type="button">取消</button>
</body></html>"##,
        id = escaped_id
    )
}

pub fn status_ok() -> Value {
    json!({"ok": true})
}
