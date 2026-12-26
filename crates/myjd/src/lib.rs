//! Client for the My.JDownloader API (https://api.jdownloader.org).
//!
//! Adapted from jdtui (https://github.com/rylos/jdtui), Copyright (c) 2026
//! RyLoS, MIT License. See THIRD_PARTY.md.
//!
//! The protocol is small but particular: every request carries an increasing
//! request id, server calls are signed with an HMAC over the query string,
//! device calls are AES-CBC encrypted bodies, and the encryption keys are
//! derived from the account and the session token. This module implements
//! exactly that and nothing else; the JDownloader-specific calls live in
//! `api.rs`.

use std::fmt;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aes::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use hmac::{Hmac, KeyInit, Mac};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

const API_URL: &str = "https://api.jdownloader.org";
pub const APP_KEY: &str = "myjdowngui-rust";
const API_VERSION: u32 = 1;
const CONTENT_TYPE: &str = "application/aesjson-jd; charset=utf-8";
/// Timeout of an ordinary call over a direct connection.
const DIRECT_TIMEOUT: Duration = Duration::from_secs(5);

/// Same set Python's `urllib.parse.quote` leaves untouched, which is what the
/// server signs against.
const QUERY_ENCODE: &AsciiSet = &NON_ALPHANUMERIC.remove(b'_').remove(b'.').remove(b'-').remove(b'~').remove(b'/');

type Aes128CbcEnc = cbc::Encryptor<aes::Aes128>;
type Aes128CbcDec = cbc::Decryptor<aes::Aes128>;
type HmacSha256 = Hmac<Sha256>;

#[derive(Debug)]
pub enum Error {
    /// The server rejected the request; `kind` is its error type, such as
    /// `AUTH_FAILED`, `TOKEN_INVALID`, `OFFLINE` or `OUTDATED`.
    Api { source: String, kind: String },
    /// Transport or decoding failure.
    Transport(String),
    /// A call was made without a session.
    NotConnected,
    /// A local, user-facing error not caused by the transport or the API.
    Message(String),
}

impl Error {
    /// Whether the credentials themselves were refused.
    pub fn is_auth_failure(&self) -> bool {
        matches!(self, Error::Api { kind, .. } if kind == "AUTH_FAILED" || kind == "EMAIL_INVALID")
    }

    /// Whether the session is gone and a reconnect is worth trying.
    pub fn is_session_expired(&self) -> bool {
        matches!(self, Error::Api { kind, .. } if kind == "TOKEN_INVALID" || kind == "SESSION_EXPIRED")
    }

    /// Whether the request never got a proper answer: connection refused,
    /// timeout, garbage on the wire. On a direct connection that means the
    /// route is gone, not that JDownloader refused the call.
    pub fn is_transport(&self) -> bool {
        matches!(self, Error::Transport(_))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Api { source, kind } => write!(f, "{kind} ({source})"),
            Error::Transport(msg) => write!(f, "{msg}"),
            Error::NotConnected => write!(f, "not connected"),
            Error::Message(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<ureq::Error> for Error {
    fn from(e: ureq::Error) -> Self {
        Error::Transport(e.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Transport(format!("bad json from server: {e}"))
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    #[serde(rename = "type", default)]
    pub kind: String,
}

#[derive(Deserialize)]
struct SessionResponse {
    sessiontoken: String,
    regaintoken: String,
}

#[derive(Deserialize)]
struct DeviceList {
    list: Vec<Device>,
}

#[derive(Deserialize)]
struct ApiError {
    #[serde(default)]
    src: String,
    #[serde(rename = "type", default)]
    r#type: String,
}

#[derive(Deserialize)]
struct DeviceResponse<T> {
    rid: i64,
    data: T,
}

/// Session keys. Kept together because they change together on (re)connect.
#[derive(Clone)]
struct Session {
    session_token: String,
    regain_token: String,
    server_key: [u8; 32],
    device_key: [u8; 32],
}

/// A client session. Clones share the monotonic request-id counter and the
/// current tokens, so one clone can be handed to a background poll while
/// the original keeps serving actions and device switches.
#[derive(Clone)]
pub struct MyJd {
    agent: ureq::Agent,
    login_secret: [u8; 32],
    device_secret: [u8; 32],
    email: String,
    /// Shared between clones so a reconnect on one worker is seen by all.
    session: Arc<Mutex<Option<Session>>>,
    /// Serialises reconnects so two concurrent callers cannot rotate the
    /// session token under each other.
    reconnect_lock: Arc<Mutex<()>>,
    last_rid: Arc<AtomicI64>,
    /// Base url of a direct connection to the current device, such as
    /// `http://192.168.1.20:3129`; device calls go there instead of the
    /// relay while it is set. Shared between clones so a route that stops
    /// answering is dropped for every caller at once.
    direct: Arc<Mutex<Option<String>>>,
}

impl MyJd {
    pub fn new(email: &str, password: &str) -> Self {
        // Spaces never belong in an e-mail address, and My.JDownloader wants
        // it lower-case for the signature; normalise once here so a pasted
        // or auto-completed address cannot cause a confusing EMAIL_INVALID.
        let email = normalize_email(email);
        let agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).build().new_agent();
        Self {
            agent,
            login_secret: secret(&email, password, "server"),
            device_secret: secret(&email, password, "device"),
            email,
            session: Arc::new(Mutex::new(None)),
            reconnect_lock: Arc::new(Mutex::new(())),
            last_rid: Arc::new(AtomicI64::new(0)),
            direct: Arc::new(Mutex::new(None)),
        }
    }

    /// Open a session. The response is encrypted with the login secret, and
    /// from then on the server and device keys derive from the session token.
    pub fn connect(&mut self) -> Result<()> {
        *self.session.lock().expect("session lock poisoned") = None;
        let params = [("email", self.email.clone()), ("appkey", APP_KEY.to_string())];
        let resp: SessionResponse = self.server_get("/my/connect", &params)?;
        self.install_session(resp, None);
        Ok(())
    }

    /// Renew an expired session without sending the password again.
    pub fn reconnect(&mut self) -> Result<()> {
        let lock = Arc::clone(&self.reconnect_lock);
        let _guard = lock.lock().expect("reconnect lock poisoned");
        self.reconnect_locked()
    }

    /// Reconnect only if the session token is still the one that failed.
    /// A concurrent clone may already have renewed it; reconnecting again
    /// would rotate the token under that caller.
    pub fn reconnect_if_stale(&mut self, stale_token: Option<&str>) -> Result<()> {
        let lock = Arc::clone(&self.reconnect_lock);
        let _guard = lock.lock().expect("reconnect lock poisoned");
        if let Some(stale) = stale_token
            && self.session_snapshot().is_some_and(|s| s.session_token != stale)
        {
            return Ok(());
        }
        self.reconnect_locked()
    }

    /// The current session token, if connected. Used to detect a reconnect
    /// performed by another clone while a call was in flight.
    pub fn current_session_token(&self) -> Option<String> {
        self.session_snapshot().map(|s| s.session_token)
    }

    fn reconnect_locked(&mut self) -> Result<()> {
        let (session_token, regain_token, server_key) = match self.session_snapshot() {
            Some(s) => (s.session_token, s.regain_token, s.server_key),
            None => return Err(Error::NotConnected),
        };
        let params = [("sessiontoken", session_token), ("regaintoken", regain_token)];
        let resp: SessionResponse = self.server_get("/my/reconnect", &params)?;
        self.install_session(resp, Some(server_key));
        Ok(())
    }

    #[allow(dead_code)]
    pub fn disconnect(&mut self) -> Result<()> {
        if let Some(s) = self.session_snapshot() {
            let params = [("sessiontoken", s.session_token)];
            let _: serde_json::Value = self.server_get("/my/disconnect", &params)?;
        }
        *self.session.lock().expect("session lock poisoned") = None;
        Ok(())
    }

    pub fn list_devices(&mut self) -> Result<Vec<Device>> {
        let token = self.session_token()?;
        let resp: DeviceList = self.server_get("/my/listdevices", &[("sessiontoken", token)])?;
        Ok(resp.list)
    }

    /// Call an endpoint on a device. `params` are serialised one by one, each
    /// as its own JSON string, which is how the server expects them.
    pub fn device_call<T: DeserializeOwned>(
        &mut self,
        device_id: &str,
        path: &str,
        params: &[serde_json::Value],
    ) -> Result<T> {
        self.device_call_with_timeout(device_id, path, params, None)
    }

    /// A device call that may legitimately take longer than the agent's
    /// default, such as `/events/listen`, which blocks until an event comes
    /// or its poll timeout runs out.
    pub fn device_call_with_timeout<T: DeserializeOwned>(
        &mut self,
        device_id: &str,
        path: &str,
        params: &[serde_json::Value],
        timeout: Option<Duration>,
    ) -> Result<T> {
        let Some(session) = self.session_snapshot() else { return Err(Error::NotConnected) };
        let (session_token, device_key) = (session.session_token, session.device_key);
        let rid = self.next_rid();
        let body = serde_json::json!({
            "apiVer": API_VERSION,
            "url": path,
            "params": params.iter().map(|p| p.to_string()).collect::<Vec<_>>(),
            "rid": rid,
        });
        let encrypted = encrypt(&device_key, body.to_string().as_bytes());
        let tail = format!("/t_{session_token}_{device_id}{path}");

        if let Some(base) = self.direct() {
            // A direct route answers in milliseconds; when it does not,
            // find out soon rather than after the relay's generous timeout.
            let timeout = timeout.or(Some(DIRECT_TIMEOUT));
            match post_device(&self.agent, &format!("{base}{tail}"), &encrypted, &device_key, rid, timeout) {
                // The direct route is gone: back to the relay, for this
                // call and the ones after it, until the next probe.
                Err(e) if e.is_transport() => self.set_direct(None),
                other => return other,
            }
        }
        post_device(&self.agent, &format!("{API_URL}{tail}"), &encrypted, &device_key, rid, timeout)
    }

    /// Where device calls go: the direct address, or none for the relay.
    pub fn direct(&self) -> Option<String> {
        self.direct.lock().expect("direct lock poisoned").clone()
    }

    pub fn set_direct(&mut self, base: Option<String>) {
        *self.direct.lock().expect("direct lock poisoned") = base;
    }

    /// Try `candidates` (base urls) with a ping each, all at once, and keep
    /// the fastest that answers as the direct route. This is what the web
    /// interface does with the addresses `getDirectConnectionInfos`
    /// reports. Returns the address chosen, if any.
    pub fn probe_direct(&mut self, device_id: &str, candidates: &[String], timeout: Duration) -> Option<String> {
        let session = self.session_snapshot()?;
        let (session_token, device_key) = (session.session_token, session.device_key);
        // Every ping needs a request id of its own, handed out here since
        // the threads below cannot touch `self`.
        let requests: Vec<(String, String, i64, String)> = candidates
            .iter()
            .map(|base| {
                let rid = self.next_rid();
                let body =
                    serde_json::json!({ "apiVer": API_VERSION, "url": "/device/ping", "params": [], "rid": rid });
                let url = format!("{base}/t_{session_token}_{device_id}/device/ping");
                (base.clone(), url, rid, encrypt(&device_key, body.to_string().as_bytes()))
            })
            .collect();
        let agent = &self.agent;
        let fastest = std::thread::scope(|scope| {
            let handles: Vec<_> = requests
                .iter()
                .map(|(base, url, rid, encrypted)| {
                    scope.spawn(move || {
                        let started = std::time::Instant::now();
                        post_device::<bool>(agent, url, encrypted, &device_key, *rid, Some(timeout))
                            .ok()
                            .filter(|answered| *answered)
                            .map(|_| (started.elapsed(), base.clone()))
                    })
                })
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok().flatten()).min_by_key(|(took, base)| rank(base, *took))
        });
        let found = fastest.map(|(_, base)| base);
        self.set_direct(found.clone());
        found
    }

    // --- internals -----------------------------------------------------

    fn session_snapshot(&self) -> Option<Session> {
        self.session.lock().expect("session lock poisoned").clone()
    }

    fn session_token(&self) -> Result<String> {
        self.session_snapshot().map(|s| s.session_token).ok_or(Error::NotConnected)
    }

    fn install_session(&mut self, resp: SessionResponse, previous_server_key: Option<[u8; 32]>) {
        let token_bytes = hex_decode(&resp.sessiontoken);
        // The server key chains: on a reconnect it derives from the previous
        // server key rather than from the login secret.
        let base = previous_server_key.unwrap_or(self.login_secret);
        *self.session.lock().expect("session lock poisoned") = Some(Session {
            server_key: sha256_concat(&base, &token_bytes),
            device_key: sha256_concat(&self.device_secret, &token_bytes),
            session_token: resp.sessiontoken,
            regain_token: resp.regaintoken,
        });
    }

    /// Request ids must increase within a session; the clock alone repeats
    /// within a millisecond under load. Shared across clones so concurrent
    /// calls (a background poll and an action) never reuse an id.
    fn next_rid(&self) -> i64 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        let mut previous = self.last_rid.load(Ordering::Relaxed);
        loop {
            let next = now.max(previous.saturating_add(1));
            match self.last_rid.compare_exchange_weak(previous, next, Ordering::SeqCst, Ordering::Relaxed) {
                Ok(_) => return next,
                Err(actual) => previous = actual,
            }
        }
    }

    /// A signed GET against the `/my/*` endpoints.
    fn server_get<T: DeserializeOwned>(&mut self, path: &str, params: &[(&str, String)]) -> Result<T> {
        let rid = self.next_rid();
        let mut query = String::from(path);
        query.push('?');
        for (k, v) in params {
            query.push_str(k);
            query.push('=');
            query.push_str(&utf8_percent_encode(v, QUERY_ENCODE).to_string());
            query.push('&');
        }
        query.push_str(&format!("rid={rid}"));

        // Before a session exists the login secret signs and decrypts.
        let key = self.session_snapshot().map_or(self.login_secret, |s| s.server_key);
        let signature = hmac_hex(&key, query.as_bytes());
        let url = format!("{API_URL}{query}&signature={signature}");

        let response = self.agent.get(&url).config().http_status_as_error(false).build().call()?;
        let status = response.status().as_u16();
        let text = response.into_body().read_to_string()?;
        if status != 200 {
            return Err(parse_error(&text, None));
        }
        let plain = decrypt(&key, &text)?;
        Ok(serde_json::from_slice(&plain)?)
    }
}

/// How good a direct route is: IPv6 before IPv4, then the quickest to
/// answer.
///
/// The order is not about speed. An IPv4 address is often behind
/// carrier-grade NAT, where the address JDownloader believes it has is
/// shared with other customers and may not lead back to it at all, while
/// IPv6 is native and reaches the machine itself. Suggested by the
/// JDownloader team.
fn rank(base: &str, took: Duration) -> (u8, Duration) {
    // Only an IPv6 authority is bracketed: http://[2001:db8::1]:3129
    let ipv6 = base.contains('[');
    (u8::from(!ipv6), took)
}

/// One encrypted device call to `url`, whatever host it points at.
fn post_device<T: DeserializeOwned>(
    agent: &ureq::Agent,
    url: &str,
    encrypted: &str,
    device_key: &[u8; 32],
    rid: i64,
    timeout: Option<Duration>,
) -> Result<T> {
    let mut request = agent.post(url).header("Content-Type", CONTENT_TYPE).config().http_status_as_error(false);
    if let Some(t) = timeout {
        request = request.timeout_global(Some(t));
    }
    let response = request.build().send(encrypted.as_bytes())?;
    let status = response.status().as_u16();
    let text = response.into_body().read_to_string()?;
    if status != 200 {
        return Err(parse_error(&text, Some(device_key)));
    }
    let plain = decrypt(device_key, &text)?;
    let parsed: DeviceResponse<T> = serde_json::from_slice(&plain)?;
    if parsed.rid != rid {
        return Err(Error::Transport(format!("request id mismatch: sent {rid}, got {}", parsed.rid)));
    }
    Ok(parsed.data)
}

fn parse_error(text: &str, device_key: Option<&[u8; 32]>) -> Error {
    let plain = serde_json::from_str::<ApiError>(text).ok().or_else(|| {
        device_key.and_then(|k| decrypt(k, text).ok()).and_then(|b| serde_json::from_slice::<ApiError>(&b).ok())
    });
    match plain {
        Some(e) => Error::Api { source: e.src, kind: e.r#type },
        None => Error::Transport(format!("server error: {}", text.trim())),
    }
}

// --- primitives --------------------------------------------------------------

/// Canonical account e-mail: no whitespace, lower-case.
pub fn normalize_email(email: &str) -> String {
    email.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase()
}

/// A deliberately light client-side check. The server remains the
/// authority; this only catches obvious typos before a round trip.
pub fn is_valid_email(email: &str) -> bool {
    if email.chars().any(char::is_whitespace) {
        return false;
    }
    let Some((local, domain)) = email.split_once('@') else { return false };
    !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains("..")
}

/// SHA-256 of lowercase email + password + domain, the root of every key.
pub fn secret(email: &str, password: &str, domain: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(email.to_lowercase().as_bytes());
    h.update(password.as_bytes());
    h.update(domain.to_lowercase().as_bytes());
    h.finalize().into()
}

fn sha256_concat(a: &[u8], b: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(a);
    h.update(b);
    h.finalize().into()
}

pub fn hmac_hex(key: &[u8], data: &[u8]) -> String {
    let mut mac = HmacSha256::new_from_slice(key).expect("hmac accepts any key length");
    mac.update(data);
    hex_encode(&mac.finalize().into_bytes())
}

/// AES-128-CBC with PKCS#7, base64 encoded. The 32-byte token splits into
/// iv (first half) and key (second half).
pub fn encrypt(token: &[u8; 32], plain: &[u8]) -> String {
    let (iv, key) = token.split_at(16);
    let enc = Aes128CbcEnc::new_from_slices(key, iv).expect("fixed-size key and iv");
    BASE64.encode(enc.encrypt_padded_vec::<Pkcs7>(plain))
}

pub fn decrypt(token: &[u8; 32], data: &str) -> Result<Vec<u8>> {
    let (iv, key) = token.split_at(16);
    let raw = BASE64.decode(data.trim()).map_err(|e| Error::Transport(format!("response is not base64: {e}")))?;
    let dec = Aes128CbcDec::new_from_slices(key, iv).expect("fixed-size key and iv");
    dec.decrypt_padded_vec::<Pkcs7>(&raw)
        .map_err(|_| Error::Transport("response failed to decrypt (wrong key?)".into()))
}

pub fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn hex_decode(s: &str) -> Vec<u8> {
    (0..s.len().saturating_sub(1)).step_by(2).filter_map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

#[cfg(test)]
mod tests {
    //! Expected values were produced with the reference Python client
    //! (myjdapi 1.1.x) for the same inputs, so these pin byte-for-byte
    //! compatibility with the protocol as it is actually spoken.
    use super::*;

    const EMAIL: &str = "Test.User@Example.com";
    const PASSWORD: &str = "pässword";

    #[test]
    fn email_normalisation_fixes_pasted_addresses() {
        assert_eq!(normalize_email("  Gerard.Almeyda@ Gmail.com "), "gerard.almeyda@gmail.com");
        assert_eq!(normalize_email("a\tb@c.d\n"), "ab@c.d");
        assert!(is_valid_email("gerard.almeyda@gmail.com"));
        assert!(!is_valid_email("gerard.almeyda@gmail"));
        assert!(!is_valid_email("gerard.almeyda"));
        assert!(!is_valid_email("gerard.almeyda@ gmail.com"));
    }

    #[test]
    fn secrets_match_reference() {
        assert_eq!(
            hex_encode(&secret(EMAIL, PASSWORD, "server")),
            "646068ae4e3c8cc1d9be13609bdb1f18566bcf8ee02002d7aaf426823f899fa8"
        );
        assert_eq!(
            hex_encode(&secret(EMAIL, PASSWORD, "device")),
            "b3648da41f19610f89afbe4c29de3821a5ac73360f8dac2665e47daa7fe9c029"
        );
    }

    #[test]
    fn query_encoding_and_signature_match_reference() {
        let email = utf8_percent_encode(EMAIL, QUERY_ENCODE).to_string();
        let query = format!("/my/connect?email={email}&appkey={APP_KEY}&rid=1700000000000");
        assert_eq!(query, "/my/connect?email=Test.User%40Example.com&appkey=myjdowngui-rust&rid=1700000000000");
        let key = secret(EMAIL, PASSWORD, "server");
        assert_eq!(
            hmac_hex(&key, query.as_bytes()),
            "ff32cf772868bac9c2f6f7734664598d9a37ed5ed5f41026b668da14fa198c7a"
        );
    }

    #[test]
    fn aes_cbc_matches_reference() {
        let key = secret(EMAIL, PASSWORD, "server");
        let plain = r#"{"hello":"wörld","n":1}"#;
        let encrypted = encrypt(&key, plain.as_bytes());
        assert_eq!(encrypted, "4ItvyLMo6hhRuxmOgdgwMT0k1cKz2XcWCGfNse1e0cM=");
        assert_eq!(decrypt(&key, &encrypted).unwrap(), plain.as_bytes());
    }

    #[test]
    fn hex_roundtrip() {
        let bytes = [0u8, 1, 0xab, 0xff];
        assert_eq!(hex_encode(&bytes), "0001abff");
        assert_eq!(hex_decode("0001abff"), bytes);
    }
}

#[cfg(test)]
mod ranking {
    use super::*;

    #[test]
    fn ipv6_wins_even_when_it_answers_later() {
        let v6 = rank("http://[2001:db8::1]:3129", Duration::from_millis(80));
        let v4 = rank("http://192.168.1.20:3129", Duration::from_millis(3));
        assert!(v6 < v4, "IPv6 must be preferred: carrier-grade NAT often breaks the IPv4 route");
    }

    #[test]
    fn within_a_family_the_quickest_wins() {
        let near = rank("http://192.168.1.20:3129", Duration::from_millis(3));
        let far = rank("http://203.0.113.7:3129", Duration::from_millis(120));
        assert!(near < far);
    }
}

#[cfg(test)]
mod live {
    //! Talks to the real service. Run with `cargo test -p myjd -- --ignored --nocapture`.
    //! Credentials come from MYJD_EMAIL / MYJD_PASSWORD or from the file named by
    //! MYJD_TEST_CREDENTIALS (default ~/.config/myjdowngui-rust/test-credentials.toml).
    use super::*;

    pub(crate) fn credentials() -> Option<(String, String)> {
        if let (Ok(email), Ok(password)) = (std::env::var("MYJD_EMAIL"), std::env::var("MYJD_PASSWORD"))
            && !email.is_empty()
            && !password.is_empty()
        {
            return Some((email, password));
        }
        let path = std::env::var("MYJD_TEST_CREDENTIALS").map(std::path::PathBuf::from).ok().or_else(|| {
            std::env::var_os("HOME")
                .map(|h| std::path::PathBuf::from(h).join(".config/myjdowngui-rust/test-credentials.toml"))
        })?;
        let text = std::fs::read_to_string(path).ok()?;
        #[derive(Deserialize)]
        struct Creds {
            email: String,
            password: String,
        }
        let creds: Creds = toml::from_str(&text).ok()?;
        Some((creds.email, creds.password))
    }

    #[test]
    #[ignore]
    fn wrong_credentials_are_refused_cleanly() {
        let mut jd = MyJd::new("nobody@example.invalid", "definitely-wrong");
        let err = jd.connect().expect_err("bogus credentials must fail");
        println!("server said: {err}");
        assert!(err.is_auth_failure(), "expected AUTH_FAILED, got {err:?}");
    }

    #[test]
    #[ignore]
    fn real_login_lists_devices() {
        let Some((email, password)) = credentials() else {
            eprintln!("no test credentials; skipping");
            return;
        };
        let mut jd = MyJd::new(&email, &password);
        jd.connect().expect("connect");
        let devices = jd.list_devices().expect("list devices");
        println!("devices: {}", devices.len());
        for d in &devices {
            println!("  {} [{}] {}", d.name, d.kind, d.id);
        }
        assert!(!devices.is_empty());
        jd.disconnect().expect("disconnect");
    }
}
