//! Local Click'N'Load server.
//!
//! Websites with Click'N'Load buttons talk to `http://127.0.0.1:9666`
//! (detection via `/jdcheck.js` and `/crossdomain.xml`, packages via
//! `/flash/add`, `/flash/addcrypted2` and `/flashgot_add`). When JDownloader
//! runs remotely, this module impersonates its local endpoint and hands the
//! parsed package to the app, which forwards it over My.JDownloader.

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use aes::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::ZeroPadding};
use base64::Engine as _;
use serde_json::Value;

type Aes128CbcDec = cbc::Decryptor<aes::Aes128>;

const MAX_HEADER: usize = 32 * 1024;
const MAX_BODY: usize = 2 * 1024 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(4);

/// One package captured from the browser.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CnlPackage {
    pub urls: Vec<String>,
    pub package: Option<String>,
    pub source: Option<String>,
    pub comment: Option<String>,
    pub passwords: Vec<String>,
}

/// A running local Click'N'Load listener. Dropping it stops the thread.
pub struct CnlServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl CnlServer {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for CnlServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// Start listening on `127.0.0.1:port`. `wake` is called after a package is
/// captured so the UI can react immediately.
pub fn start(port: u16, wake: Arc<dyn Fn() + Send + Sync>) -> Result<(CnlServer, Receiver<CnlPackage>), String> {
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop);
    let join = thread::Builder::new()
        .name("jd-cnl".into())
        .spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        if handle_connection(&mut stream, &tx) {
                            wake();
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => break,
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok((CnlServer { addr, stop, join: Some(join) }, rx))
}

fn handle_connection(stream: &mut TcpStream, tx: &Sender<CnlPackage>) -> bool {
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(READ_TIMEOUT));
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0_u8; 4096];
    let header_end;
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => return false,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = find_header_end(&buf) {
                    header_end = pos;
                    break;
                }
                if buf.len() > MAX_HEADER {
                    send_response(stream, 431, "text/plain; charset=utf-8", "request header too large");
                    return false;
                }
            }
            Err(_) => return false,
        }
    }

    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.split("\r\n");
    let Some(request_line) = lines.next() else { return false };
    let mut parts = request_line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        send_response(stream, 400, "text/plain; charset=utf-8", "bad request");
        return false;
    };
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };
    let mut content_length = 0_usize;
    let mut content_type = String::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim();
            if name == "content-length" {
                content_length = value.parse().unwrap_or(usize::MAX);
            } else if name == "content-type" {
                content_type = value.to_ascii_lowercase();
            }
        }
    }
    if content_length > MAX_BODY {
        send_response(stream, 413, "text/plain; charset=utf-8", "request body too large");
        return false;
    }
    let body_start = header_end + 4;
    while buf.len() < body_start + content_length {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(_) => break,
        }
        if buf.len() > body_start + MAX_BODY {
            send_response(stream, 413, "text/plain; charset=utf-8", "request body too large");
            return false;
        }
    }
    let body_bytes = &buf[body_start..buf.len().min(body_start + content_length)];
    let body = String::from_utf8_lossy(body_bytes).to_string();

    if method.eq_ignore_ascii_case("OPTIONS") {
        send_response(stream, 200, "text/plain; charset=utf-8", "");
        return false;
    }

    match (method.to_ascii_uppercase().as_str(), path) {
        ("GET", "/jdcheck.js") => {
            send_response(
                stream,
                200,
                "application/javascript; charset=utf-8",
                "jdownloader=true;\nvar version='9.581';",
            );
            false
        }
        ("GET", "/crossdomain.xml") => {
            send_response(
                stream,
                200,
                "application/xml; charset=utf-8",
                r#"<?xml version="1.0"?>
<!DOCTYPE cross-domain-policy SYSTEM "http://www.macromedia.com/xml/dtds/cross-domain-policy.dtd">
<cross-domain-policy>
<allow-access-from domain="*"/>
</cross-domain-policy>"#,
            );
            false
        }
        ("GET", "/flash") | ("GET", "/flash/") | ("GET", "/") | ("GET", "/help.html") => {
            send_response(
                stream,
                200,
                "text/html; charset=utf-8",
                "<!doctype html><meta charset=utf-8><title>JDownloader Click'N'Load</title>\
                 <h1>JDownloader Click'N'Load</h1><p>myjdowngui-rust is listening for Click'N'Load requests.</p>",
            );
            false
        }
        ("GET", "/flash/add") => match package_from_fields(&parse_form(query)) {
            Some(pkg) => enqueue_and_reply(stream, tx, pkg),
            None => {
                send_response(stream, 400, "text/plain; charset=utf-8", "no links");
                false
            }
        },
        ("POST", "/flash/add") => {
            let package = if content_type.contains("json") || body.trim_start().starts_with('{') {
                serde_json::from_str::<Value>(&body).ok().and_then(|v| package_from_json(&v))
            } else {
                package_from_fields(&parse_form(&body))
            };
            match package {
                Some(pkg) => enqueue_and_reply(stream, tx, pkg),
                None => {
                    send_response(stream, 400, "text/plain; charset=utf-8", "no links");
                    false
                }
            }
        }
        ("GET", "/flashgot_add") | ("POST", "/flashgot_add") => {
            let fields = if method.eq_ignore_ascii_case("POST") { parse_form(&body) } else { parse_form(query) };
            match package_from_fields(&fields) {
                Some(pkg) => enqueue_and_reply(stream, tx, pkg),
                None => {
                    send_response(stream, 400, "text/plain; charset=utf-8", "no links");
                    false
                }
            }
        }
        ("POST", "/flash/addcrypted2") => match package_from_cnl2(&body) {
            Some(pkg) => enqueue_and_reply(stream, tx, pkg),
            None => {
                send_response(stream, 400, "text/plain; charset=utf-8", "invalid encrypted package");
                false
            }
        },
        _ => {
            send_response(stream, 404, "text/plain; charset=utf-8", "not found");
            false
        }
    }
}

fn enqueue_and_reply(stream: &mut TcpStream, tx: &Sender<CnlPackage>, package: CnlPackage) -> bool {
    if tx.send(package).is_err() {
        send_response(stream, 503, "text/plain; charset=utf-8", "receiver closed");
        return false;
    }
    send_response(stream, 200, "text/plain; charset=utf-8", "success\r\n");
    true
}

fn send_response(stream: &mut TcpStream, status: u16, content_type: &str, body: &str) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type\r\n\
         Access-Control-Allow-Private-Network: true\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_form(input: &str) -> Vec<(String, String)> {
    input
        .split('&')
        .filter(|pair| !pair.is_empty())
        .filter_map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let key = String::from_utf8_lossy(&percent_decode(key, true)).to_string();
            let value = String::from_utf8_lossy(&percent_decode(value, true)).to_string();
            (!key.is_empty()).then_some((key, value))
        })
        .collect()
}

fn percent_decode(input: &str, plus_as_space: bool) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' if plus_as_space => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                if let (Some(hi), Some(lo)) = (hi, lo) {
                    out.push((hi * 16 + lo) as u8);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

fn field_values<'a>(fields: &'a [(String, String)], names: &[&str]) -> Vec<&'a str> {
    fields
        .iter()
        .filter(|(key, _)| names.iter().any(|name| key.eq_ignore_ascii_case(name)))
        .map(|(_, value)| value.as_str())
        .collect()
}

fn first_field(fields: &[(String, String)], names: &[&str]) -> Option<String> {
    field_values(fields, names).into_iter().map(str::trim).find(|v| !v.is_empty()).map(str::to_string)
}

fn package_from_fields(fields: &[(String, String)]) -> Option<CnlPackage> {
    let mut urls = Vec::new();
    for value in field_values(fields, &["urls", "url"]) {
        urls.extend(split_lines(value));
    }
    if urls.is_empty() {
        return None;
    }
    let passwords = field_values(fields, &["passwords", "password"]).into_iter().flat_map(split_lines).collect();
    Some(CnlPackage {
        urls,
        package: first_field(fields, &["package", "packagename", "packageName"]),
        source: first_field(fields, &["source", "referer", "referrer"]),
        comment: first_field(fields, &["comment", "description"]),
        passwords,
    })
}

fn json_strings(value: &Value) -> Vec<String> {
    match value {
        Value::String(s) => split_lines(s),
        Value::Array(items) => items.iter().filter_map(Value::as_str).flat_map(split_lines).collect(),
        _ => Vec::new(),
    }
}

fn json_first_string(value: &Value, names: &[&str]) -> Option<String> {
    for name in names {
        if let Some(s) = value.get(*name).and_then(Value::as_str)
            && !s.trim().is_empty()
        {
            return Some(s.trim().to_string());
        }
    }
    None
}

fn package_from_json(value: &Value) -> Option<CnlPackage> {
    let mut urls = Vec::new();
    for name in ["urls", "url"] {
        if let Some(v) = value.get(name) {
            urls.extend(json_strings(v));
        }
    }
    if urls.is_empty() {
        return None;
    }
    let passwords = value.get("passwords").or_else(|| value.get("password")).map(json_strings).unwrap_or_default();
    Some(CnlPackage {
        urls,
        package: json_first_string(value, &["package", "packageName", "packagename"]),
        source: json_first_string(value, &["source", "referer", "referrer"]),
        comment: json_first_string(value, &["comment", "description"]),
        passwords,
    })
}

fn split_lines(value: &str) -> Vec<String> {
    value.split(['\r', '\n']).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

fn package_from_cnl2(body: &str) -> Option<CnlPackage> {
    let fields = parse_form(body);
    let crypted = first_field(&fields, &["crypted"])?;
    let jk = first_field(&fields, &["jk"])?;
    let key = extract_jk_key(&jk)?;
    let decoded = base64::engine::general_purpose::STANDARD.decode(crypted.replace(' ', "+").as_bytes()).ok()?;
    let dec = Aes128CbcDec::new_from_slices(&key, &key).ok()?;
    let mut plain = dec.decrypt_padded_vec::<ZeroPadding>(&decoded).ok()?;
    while plain.last() == Some(&0) {
        plain.pop();
    }
    let text = String::from_utf8(plain).ok()?;
    let urls = split_lines(&text);
    if urls.is_empty() {
        return None;
    }
    let passwords = field_values(&fields, &["passwords", "password"]).into_iter().flat_map(split_lines).collect();
    Some(CnlPackage {
        urls,
        package: first_field(&fields, &["package", "packagename", "packageName"]),
        source: first_field(&fields, &["source", "referer", "referrer"]),
        comment: first_field(&fields, &["comment", "description"]),
        passwords,
    })
}

/// Resolve the AES key returned by a Click'N'Load 2 `jk` snippet without
/// executing arbitrary JavaScript. Supports the common
/// `function f(){ return 'hex'; }` form, string concatenation and parentheses.
fn extract_jk_key(js: &str) -> Option<[u8; 16]> {
    let bytes = js.as_bytes();
    let mut search = 0;
    while let Some(offset) = find_word(&bytes[search..], b"return") {
        let start = search + offset + b"return".len();
        if let Some(value) = parse_js_string_expr(&js[start..]) {
            let decoded = decode_hex(&value);
            if decoded.len() >= 16 {
                return decoded[..16].try_into().ok();
            }
            if value.len() >= 16 {
                return value.as_bytes()[..16].try_into().ok();
            }
        }
        search += offset + 1;
    }
    None
}

fn find_word(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle).filter(|&pos| {
        let before = pos.checked_sub(1).map(|i| haystack[i]);
        let after = haystack.get(pos + needle.len()).copied();
        let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$';
        !before.is_some_and(is_word) && !after.is_some_and(is_word)
    })
}

fn decode_hex(value: &str) -> Vec<u8> {
    if !value.len().is_multiple_of(2) || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Vec::new();
    }
    (0..value.len()).step_by(2).filter_map(|i| u8::from_str_radix(&value[i..i + 2], 16).ok()).collect()
}

fn parse_js_string_expr(input: &str) -> Option<String> {
    let mut parser = JsExpr { input, pos: 0 };
    parser.skip_ws();
    parser.skip_open_parens();
    let mut out = String::new();
    loop {
        parser.skip_ws();
        while parser.peek() == Some(b'(') {
            parser.pos += 1;
            parser.skip_ws();
        }
        let quote = parser.peek()?;
        if quote != b'\'' && quote != b'"' {
            return None;
        }
        out.push_str(&parser.parse_string(quote)?);
        parser.skip_ws_close_parens();
        parser.skip_ws();
        if parser.peek() == Some(b'+') {
            parser.pos += 1;
            continue;
        }
        break;
    }
    let rest = parser.input[parser.pos..].trim_start();
    if rest.is_empty() || rest.starts_with(';') || rest.starts_with('}') { Some(out) } else { None }
}

struct JsExpr<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> JsExpr<'a> {
    fn peek(&self) -> Option<u8> {
        self.input.as_bytes().get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn skip_open_parens(&mut self) {
        while self.peek() == Some(b'(') {
            self.pos += 1;
            self.skip_ws();
        }
    }

    fn skip_ws_close_parens(&mut self) {
        loop {
            self.skip_ws();
            if self.peek() == Some(b')') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_string(&mut self, quote: u8) -> Option<String> {
        self.pos += 1;
        let mut out = String::new();
        while let Some(b) = self.peek() {
            self.pos += 1;
            if b == quote {
                return Some(out);
            }
            if b == b'\\' {
                let esc = self.peek()?;
                self.pos += 1;
                match esc {
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'\\' => out.push('\\'),
                    b'\'' => out.push('\''),
                    b'"' => out.push('"'),
                    b'x' => {
                        let hex = self.take_hex(2)?;
                        out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                    }
                    b'u' => {
                        let hex = self.take_hex(4)?;
                        out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                    }
                    other => out.push(other as char),
                }
            } else {
                // Preserve UTF-8 while stepping byte by byte.
                let start = self.pos - 1;
                let ch = self.input[start..].chars().next()?;
                out.push(ch);
                self.pos = start + ch.len_utf8();
            }
        }
        None
    }

    fn take_hex(&mut self, count: usize) -> Option<String> {
        let end = self.pos + count;
        let hex = self.input.get(self.pos..end)?;
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        self.pos = end;
        Some(hex.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn request(addr: SocketAddr, raw: &str) -> String {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream.write_all(raw.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    }

    #[test]
    fn detection_endpoints_and_cors() {
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let (server, rx) = start(0, wake).unwrap();
        let addr = server.addr();
        let jdcheck = request(addr, "GET /jdcheck.js HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(jdcheck.contains("200 OK"));
        assert!(jdcheck.contains("jdownloader=true"));
        assert!(jdcheck.contains("Access-Control-Allow-Origin: *"));
        let cross = request(addr, "GET /crossdomain.xml HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(cross.contains("allow-access-from domain=\"*\""));
        let options = request(addr, "OPTIONS /flash/add HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(options.contains("Access-Control-Allow-Methods"));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn plain_cnl_form_parses_package() {
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let (server, rx) = start(0, wake).unwrap();
        let body = "urls=https%3A%2F%2Fexample.com%2Fa%0D%0Ahttps%3A%2F%2Fexample.com%2Fb&package=My+Pack&passwords=secret&source=https%3A%2F%2Fexample.com";
        let raw = format!(
            "POST /flash/add HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let response = request(server.addr(), &raw);
        assert!(response.contains("200 OK"));
        assert!(response.contains("success"));
        let pkg = rx.try_recv().unwrap();
        assert_eq!(pkg.urls, vec!["https://example.com/a", "https://example.com/b"]);
        assert_eq!(pkg.package.as_deref(), Some("My Pack"));
        assert_eq!(pkg.passwords, vec!["secret"]);
        assert_eq!(pkg.source.as_deref(), Some("https://example.com"));
    }

    #[test]
    fn cnl2_wiki_vector_decrypts() {
        let jk = "function f(){ return '31323334353637383930393837363534';}";
        let crypted = "DRurBGEf2ntP7Z0WDkMP8e1ZeK7PswJGeBHCg4zEYXZSE3Qqxsbi5EF1KosgkKQ9SL8qOOUAI+eDPFypAtQS9A==";
        let body = format!("jk={}&crypted={}", percent_encode(jk), percent_encode(crypted));
        let pkg = package_from_cnl2(&body).unwrap();
        assert_eq!(pkg.urls, vec!["http://rapidshare.com/files/285626259/jDownloader.dmg"]);
    }

    #[test]
    fn flashgot_query_and_json_work() {
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let (server, rx) = start(0, wake).unwrap();
        let addr = server.addr();
        let query = "urls=https%3A%2F%2Fexample.com%2Fone&referer=https%3A%2F%2Fsite";
        let raw = format!("GET /flashgot_add?{query} HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(request(addr, &raw).contains("200 OK"));
        assert_eq!(rx.try_recv().unwrap().urls, vec!["https://example.com/one"]);

        let body = r#"{"urls":["https://example.com/j1","https://example.com/j2"],"packageName":"JsonPack"}"#;
        let raw = format!(
            "POST /flash/add HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        assert!(request(addr, &raw).contains("200 OK"));
        let pkg = rx.try_recv().unwrap();
        assert_eq!(pkg.urls.len(), 2);
        assert_eq!(pkg.package.as_deref(), Some("JsonPack"));
    }

    #[test]
    fn jk_parser_supports_concatenation_and_rejects_bad_inputs() {
        let key = extract_jk_key("function f(){ return ('3132' + \"3334\" + '353637383930393837363534'); }").unwrap();
        assert_eq!(&key, b"1234567890987654");
        assert!(extract_jk_key("function f(){ alert('x'); return unknown; }").is_none());
    }

    fn percent_encode(input: &str) -> String {
        let mut out = String::new();
        for b in input.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
                b' ' => out.push('+'),
                _ => out.push_str(&format!("%{b:02X}")),
            }
        }
        out
    }
}
