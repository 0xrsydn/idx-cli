use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use super::paste::{API_HOST, REFRESH_COOKIE, SIGNED_IN_FLAG_COOKIE, STORE_COOKIE};
use crate::error::IdxError;

const MAX_BODY: usize = 64 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_CONNECTIONS: usize = 16;
const SECRET_BYTES: usize = 16;
const CROSS_SITE_REFUSAL: &str = "This request came from another site. Open the sign-in page \
itself and send the session from there.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicUrl(String);

impl PublicUrl {
    pub fn parse(raw: &str) -> Result<Self, IdxError> {
        let url = raw.trim().trim_end_matches('/');
        let authority = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .map(|rest| rest.split('/').next().unwrap_or_default())
            .unwrap_or_default();
        let plain = url.chars().all(|c| {
            c.is_ascii_graphic() && !matches!(c, '?' | '#' | '"' | '\'' | '<' | '>' | '\\')
        });
        if authority.is_empty() || !plain {
            return Err(IdxError::InvalidInput(format!(
                "invalid sign-in page URL '{raw}': expected http(s)://host[:port][/path] with no \
                 query or fragment, such as https://idx.example.ts.net"
            )));
        }
        Ok(Self(url.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn authority(&self) -> &str {
        let rest = self.0.split_once("://").map_or("", |(_, rest)| rest);
        rest.split('/').next().unwrap_or_default()
    }
}

pub fn parse_listen(raw: &str, default_port: u16) -> Result<SocketAddr, IdxError> {
    let value = raw.trim();
    if let Ok(ip) = value.trim_matches(['[', ']']).parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, default_port));
    }
    value
        .to_socket_addrs()
        .ok()
        .and_then(|mut found| found.next())
        .ok_or_else(|| {
            IdxError::InvalidInput(format!(
                "invalid sign-in page address '{raw}': expected HOST:PORT or an IP address, such \
                 as 127.0.0.1:7878 or 0.0.0.0:7878"
            ))
        })
}

pub struct LoginPage {
    listener: TcpListener,
    local: SocketAddr,
    secret: String,
    public_url: Option<PublicUrl>,
}

impl LoginPage {
    pub fn bind(listen: SocketAddr, public_url: Option<PublicUrl>) -> Result<Self, IdxError> {
        let listener = TcpListener::bind(listen).map_err(|e| {
            IdxError::Io(format!(
                "cannot open the Stockbit login page on {listen}: {e}"
            ))
        })?;
        let local = listener
            .local_addr()
            .map_err(|e| IdxError::Io(e.to_string()))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| IdxError::Io(e.to_string()))?;
        Ok(Self {
            listener,
            local,
            secret: random_secret()?,
            public_url,
        })
    }

    pub fn url(&self) -> String {
        match &self.public_url {
            Some(base) => format!("{}{}", base.as_str(), self.path()),
            None => format!("http://{}{}", self.reachable_at(), self.path()),
        }
    }

    pub fn listen(&self) -> SocketAddr {
        self.local
    }

    pub fn port(&self) -> u16 {
        self.local.port()
    }

    pub fn open_to_network(&self) -> bool {
        !self.local.ip().is_loopback()
    }

    pub fn forward(&self) -> Option<String> {
        (self.public_url.is_none() && !self.open_to_network()).then(|| ssh_forward(self.port()))
    }

    fn path(&self) -> String {
        format!("/login/{}", self.secret)
    }

    fn reachable_at(&self) -> String {
        match host_name().filter(|_| self.local.ip().is_unspecified()) {
            Some(name) => format!("{name}:{}", self.port()),
            None => self.local.to_string(),
        }
    }

    pub fn wait<F>(&self, timeout: Duration, verify: F) -> Result<(), IdxError>
    where
        F: Fn(&str) -> Result<(), IdxError> + Send + Sync + 'static,
    {
        self.wait_with(timeout, None, verify)
    }

    pub fn wait_with<F>(
        &self,
        timeout: Duration,
        pastes: Option<&Receiver<String>>,
        verify: F,
    ) -> Result<(), IdxError>
    where
        F: Fn(&str) -> Result<(), IdxError> + Send + Sync + 'static,
    {
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let accepted = std::sync::Mutex::new(false);
        let verify_once = std::sync::Arc::new(move |paste: &str| {
            let mut accepted = accepted.lock().unwrap_or_else(|e| e.into_inner());
            if !*accepted {
                verify(paste)?;
                *accepted = true;
            }
            Ok(())
        });
        let site = std::sync::Arc::new(Site {
            path: self.path(),
            html: page_html(timeout),
            public_authority: self
                .public_url
                .as_ref()
                .map(|url| url.authority().to_string()),
        });
        let busy = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let deadline = Instant::now() + timeout;
        loop {
            if done_rx.try_recv().is_ok() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                break;
            }
            if let Some(paste) = pastes.and_then(|pastes| pastes.try_recv().ok()) {
                match (*verify_once)(&paste) {
                    Ok(()) => return Ok(()),
                    Err(err) => {
                        crate::runtime::warn(format!("{err}; paste it again, or use the page"))
                    }
                }
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if busy.load(std::sync::atomic::Ordering::Relaxed) >= MAX_CONNECTIONS {
                        continue;
                    }
                    busy.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let (verify_once, site) = (verify_once.clone(), site.clone());
                    let busy = busy.clone();
                    let done = done_tx.clone();
                    std::thread::spawn(move || {
                        if serve_once(stream, &site, verify_once.as_ref()) {
                            let _ = done.send(());
                        }
                        busy.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(e) => return Err(IdxError::Io(format!("stockbit login page: {e}"))),
            }
        }
        Err(IdxError::Io(format!(
            "the Stockbit login page timed out after {}s; its URL was {} (start the sign-in \
             again for a new one)",
            timeout.as_secs(),
            self.url()
        )))
    }
}

struct Site {
    path: String,
    html: String,
    public_authority: Option<String>,
}

impl Site {
    fn serves(&self, request_path: &str) -> bool {
        request_path.ends_with(&self.path)
    }
}

fn page_html(timeout: Duration) -> String {
    PAGE.replace("__MINUTES__", &timeout.as_secs().div_ceil(60).to_string())
        .replace("__STORE_COOKIE__", STORE_COOKIE)
        .replace("__REFRESH_COOKIE__", REFRESH_COOKIE)
        .replace("__SIGNED_IN_FLAG_COOKIE__", SIGNED_IN_FLAG_COOKIE)
        .replace("__API_HOST__", API_HOST)
}

pub fn ssh_forward(port: u16) -> String {
    let target = ssh_target().unwrap_or_else(|| "<this host>".to_string());
    format!("ssh -L {port}:127.0.0.1:{port} {target}")
}

fn ssh_target() -> Option<String> {
    if let Ok(connection) = std::env::var("SSH_CONNECTION") {
        let fields: Vec<&str> = connection.split_whitespace().collect();
        if let Some(server) = fields.get(2) {
            return Some(match std::env::var("USER") {
                Ok(user) => format!("{user}@{server}"),
                Err(_) => (*server).to_string(),
            });
        }
    }
    let user = std::env::var("USER").ok()?;
    Some(format!("{user}@{}", host_name()?))
}

fn host_name() -> Option<String> {
    std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/proc/sys/kernel/hostname").ok())
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
}

fn serve_once(
    mut stream: TcpStream,
    site: &Site,
    verify: &dyn Fn(&str) -> Result<(), IdxError>,
) -> bool {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let Some(request) = read_request(&mut stream) else {
        return false;
    };
    let refusal = |message: &str| serde_json::json!({ "ok": false, "message": message });
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", path) if site.serves(path) => {
            respond(
                &mut stream,
                200,
                "text/html; charset=utf-8",
                site.html.as_bytes(),
            );
        }
        ("POST", path) if site.serves(path) => {
            if !request.is_same_origin(site.public_authority.as_deref()) {
                respond(
                    &mut stream,
                    403,
                    "application/json",
                    refusal(CROSS_SITE_REFUSAL).to_string().as_bytes(),
                );
                return false;
            }
            match verify(&request.body) {
                Ok(()) => {
                    respond(
                        &mut stream,
                        200,
                        "application/json",
                        br#"{"ok":true,"message":"Connected. You can close this tab."}"#,
                    );
                    return true;
                }
                Err(err) => respond(
                    &mut stream,
                    200,
                    "application/json",
                    refusal(&err.to_string()).to_string().as_bytes(),
                ),
            }
        }
        ("GET", "/favicon.ico") => respond(&mut stream, 204, "text/plain", b""),
        _ => respond(&mut stream, 404, "text/plain", b"not found"),
    }
    false
}

fn random_secret() -> Result<String, IdxError> {
    let mut bytes = [0u8; SECRET_BYTES];
    getrandom::fill(&mut bytes).map_err(|e| {
        IdxError::Io(format!(
            "no random source for the Stockbit login page's secret: {e}"
        ))
    })?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.as_str())
    }

    fn is_same_origin(&self, public_authority: Option<&str>) -> bool {
        if let Some(site) = self.header("sec-fetch-site") {
            return site == "same-origin";
        }
        let Some(origin) = self.header("origin") else {
            return true;
        };
        let authority = origin.split_once("://").map_or(origin, |(_, rest)| rest);
        [self.header("host"), public_authority]
            .into_iter()
            .flatten()
            .any(|known| known.eq_ignore_ascii_case(authority))
    }
}

fn read_request(stream: &mut impl Read) -> Option<Request> {
    let mut raw = Vec::new();
    let mut chunk = [0u8; 2048];
    let header_end = loop {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        raw.extend_from_slice(&chunk[..n]);
        if let Some(at) = find(&raw, b"\r\n\r\n") {
            break at + 4;
        }
        if raw.len() > MAX_BODY {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&raw[..header_end]).into_owned();
    let mut lines = head.lines();
    let mut request_line = lines.next()?.split_whitespace();
    let method = request_line.next()?.to_string();
    let path = request_line.next()?.split('?').next()?.to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
        .collect();
    let length = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0)
        .min(MAX_BODY);
    let mut body = raw[header_end..].to_vec();
    while body.len() < length {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(length);
    Some(Request {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn respond(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        403 => "Forbidden",
        _ => "Not Found",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\n\
         Content-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; \
         script-src 'unsafe-inline'; connect-src 'self'\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

const PAGE: &str = r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="color-scheme" content="light dark">
<title>Connect Stockbit to idx</title>
<style>
:root{
color-scheme:light dark;
--bg:#f4f5f8;--glow:rgba(47,92,240,.10);--panel:#fff;--panel-2:#f7f8fb;
--ink:#12141a;--muted:#6a7180;--line:#e5e8ef;--line-strong:#d2d7e2;
--accent:#2f5cf0;--accent-ink:#fff;
--ok:#0e7a48;--ok-bg:#eaf7f0;--ok-line:#bfe6d1;
--err:#b42318;--err-bg:#fdf2f1;--err-line:#f0cecb;
--shadow:0 1px 2px rgba(16,24,40,.05),0 18px 40px -20px rgba(16,24,40,.25)
}
@media (prefers-color-scheme:dark){:root{
--bg:#0b0c0f;--glow:rgba(122,162,255,.09);--panel:#14161b;--panel-2:#191c22;
--ink:#edeef2;--muted:#99a0b0;--line:#252932;--line-strong:#333a46;
--accent:#7aa2ff;--accent-ink:#0b0c0f;
--ok:#5fd39a;--ok-bg:#0f1f19;--ok-line:#1e4135;
--err:#ff8f86;--err-bg:#231413;--err-line:#4a2523;
--shadow:0 1px 2px rgba(0,0,0,.5),0 18px 44px -20px rgba(0,0,0,.9)
}}
*{box-sizing:border-box}
body{margin:0;padding:clamp(20px,5vw,56px) 20px;background:var(--bg);
background-image:radial-gradient(900px 420px at 50% -180px,var(--glow),transparent 70%);
background-repeat:no-repeat;color:var(--ink);
font:15px/1.6 ui-sans-serif,system-ui,-apple-system,"Segoe UI",Roboto,"Helvetica Neue",sans-serif;
-webkit-font-smoothing:antialiased}
.card{max-width:640px;margin:0 auto;background:var(--panel);border:1px solid var(--line);
border-radius:20px;padding:clamp(24px,4.4vw,40px);box-shadow:var(--shadow)}
.brand{display:flex;align-items:center;gap:9px;font-size:13px;font-weight:600;color:var(--muted);margin-bottom:20px}
.mark{display:grid;place-items:center;width:28px;height:28px;border-radius:9px;background:var(--accent);color:var(--accent-ink)}
.mark svg{width:16px;height:16px}
.sep{opacity:.45}
h1{font-size:clamp(22px,3.2vw,26px);line-height:1.25;letter-spacing:-.02em;margin:0 0 8px;text-wrap:balance}
.lede{color:var(--muted);margin:0 0 26px}
.steps{list-style:none;margin:0;padding:0;display:grid;gap:12px}
.step{display:flex;gap:14px;border:1px solid var(--line);background:var(--panel-2);border-radius:14px;padding:16px 18px}
.num{flex:0 0 auto;display:grid;place-items:center;width:24px;height:24px;margin-top:2px;border-radius:50%;
border:1px solid var(--line-strong);background:var(--panel);color:var(--muted);font-size:12px;font-weight:700}
.step h2{font-size:15px;letter-spacing:-.01em;margin:0 0 4px}
.step p{margin:0 0 13px;color:var(--muted);font-size:14px}
.step p:last-child{margin-bottom:0}
.btn{display:inline-flex;align-items:center;gap:8px;border:1px solid transparent;border-radius:10px;
padding:10px 16px;font:inherit;font-size:14px;font-weight:600;line-height:1.2;cursor:pointer;
text-decoration:none;background:var(--accent);color:var(--accent-ink);
box-shadow:0 1px 2px rgba(16,24,40,.10);transition:filter .12s ease,transform .12s ease,background-color .12s ease}
.btn:hover{filter:brightness(1.07)}
.btn:active{transform:translateY(1px)}
.btn.ghost{background:var(--panel);color:var(--ink);border-color:var(--line-strong);box-shadow:none}
.btn.ghost:hover{background:var(--panel-2);filter:none}
.btn[disabled]{opacity:.55;cursor:progress;transform:none}
.hint{margin:13px 0 0;color:var(--muted);font-size:13px}
.manual{margin-top:14px;border:1px solid var(--line);border-radius:14px;background:var(--panel)}
summary{display:flex;align-items:center;justify-content:space-between;gap:12px;padding:14px 18px;
cursor:pointer;font-size:14px;font-weight:600;list-style:none}
summary::-webkit-details-marker{display:none}
summary svg{width:16px;height:16px;flex:0 0 auto;color:var(--muted);transition:transform .16s ease}
.manual[open] summary svg{transform:rotate(180deg)}
.manual-body{padding:0 18px 18px;border-top:1px solid var(--line)}
.mini{margin:15px 0;padding-left:19px;color:var(--muted);font-size:13.5px;line-height:1.75}
.mini li::marker{color:var(--line-strong)}
.tip{margin:14px 0 0;color:var(--muted);font-size:13.5px}
.tip+.mini{margin-top:8px}
.notice{margin:0 0 14px;padding:12px 14px;border:1px solid var(--line-strong);border-radius:11px;
background:var(--panel-2);font-size:14px}
.notice[hidden]{display:none}
textarea{width:100%;min-height:84px;border:1px solid var(--line-strong);border-radius:10px;
background:var(--panel);color:var(--ink);padding:11px 12px;resize:vertical;
font:13px/1.5 ui-monospace,SFMono-Regular,Menlo,monospace}
textarea::placeholder{color:var(--muted);opacity:.75}
.row{display:flex;flex-wrap:wrap;gap:8px;margin-top:12px}
code{font:12.5px ui-monospace,SFMono-Regular,Menlo,monospace;background:var(--panel-2);
border:1px solid var(--line);border-radius:6px;padding:1px 5px;white-space:nowrap}
kbd{font:12px ui-monospace,Menlo,monospace;background:var(--panel-2);border:1px solid var(--line-strong);
border-bottom-width:2px;border-radius:5px;padding:0 5px}
em{font-style:normal;color:var(--ink)}
.status{display:flex;align-items:center;gap:10px;margin:18px 0 0;padding:12px 14px;
border:1px solid transparent;border-radius:11px;font-size:14px;font-weight:600}
.status[hidden]{display:none}
.status.pending{color:var(--muted);background:var(--panel-2);border-color:var(--line)}
.status.pending::before{content:"";flex:0 0 auto;width:14px;height:14px;border-radius:50%;
border:2px solid var(--line-strong);border-top-color:var(--accent);animation:spin .7s linear infinite}
.status.err{color:var(--err);background:var(--err-bg);border-color:var(--err-line)}
.status.err::before{content:"!";flex:0 0 auto;display:grid;place-items:center;width:16px;height:16px;
border-radius:50%;background:var(--err);color:var(--err-bg);font-size:11px;font-weight:800}
@keyframes spin{to{transform:rotate(360deg)}}
@media (prefers-reduced-motion:reduce){
.status.pending::before{animation-duration:2.4s}
.btn{transition:none}
}
.done{padding:6px 0 10px;text-align:center}
.done[hidden]{display:none}
.done .check{display:grid;place-items:center;width:52px;height:52px;margin:0 auto 16px;
border-radius:50%;background:var(--ok-bg);border:1px solid var(--ok-line);color:var(--ok)}
.done .check svg{width:26px;height:26px}
.done h2{font-size:18px;letter-spacing:-.01em;margin:0 0 6px}
.done p{margin:0;color:var(--muted);font-size:14px}
.foot{margin-top:26px;padding-top:18px;border-top:1px solid var(--line);
color:var(--muted);font-size:13px;line-height:1.65}
.foot p{margin:0 0 8px}
.foot p:last-child{margin-bottom:0}
:focus-visible{outline:2px solid var(--accent);outline-offset:2px;border-radius:6px}
</style></head>
<body><main class="card">
<div class="brand">
<span class="mark" aria-hidden="true"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9.7 14.3 14.3 9.7"/><path d="M7.4 12.6l-1.3 1.3a3.6 3.6 0 0 0 5 5l1.3-1.3"/><path d="M16.6 11.4l1.3-1.3a3.6 3.6 0 0 0-5-5L11.6 6.4"/></svg></span>
<span>idx</span><span class="sep" aria-hidden="true">/</span><span>Stockbit</span>
</div>

<header class="head">
<h1>Connect your Stockbit account</h1>
<p class="lede">idx then reads live quotes and the order book with your own session. The session stays on this machine.</p>
</header>

<section id="app">
<ol class="steps">
<li class="step">
<span class="num" aria-hidden="true">1</span>
<div>
<h2>Sign in to Stockbit</h2>
<p>Open stockbit.com in this browser and sign in. Use a separate browser profile or a private window if you can: once idx has the session, that window is done with it. If the tab is already signed in, go to the next step.</p>
<a class="btn ghost" href="https://stockbit.com/symbol/BBCA" target="_blank" rel="noreferrer">Open stockbit.com</a>
</div>
</li>
<li class="step">
<span class="num" aria-hidden="true">2</span>
<div>
<h2>Send the session to idx</h2>
<p>While the Stockbit tab is open, click this button. It reads the session in your own browser, or, when this account keeps it where a page cannot read it, brings you back here to copy it by hand.</p>
<a class="btn" id="bookmarklet" href="javascript:void(0)">Send my Stockbit session</a>
<p class="hint">If the browser blocks it, drag the button to your bookmarks bar, open stockbit.com, then click it there.</p>
</div>
</li>
</ol>

<p id="cookie-only" class="notice" role="status" hidden>This Stockbit account keeps its session in cookies only DevTools can read. Copy it as below and paste it here.</p>
<details class="manual" id="manual">
<summary><span>Or copy the session by hand</span><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m6 9 6 6 6-6"/></svg></summary>
<div class="manual-body">
<p class="tip">Most accounts keep the session in cookies on <code>__API_HOST__</code>:</p>
<ol class="mini">
<li>On stockbit.com, signed in, open DevTools with <kbd>F12</kbd> and go to <em>Network</em>. Reload the page if the list is empty.</li>
<li>Type <code>exodus.api</code> in the filter box and right-click any request to <code>__API_HOST__</code>.</li>
<li>Choose <em>Copy</em>, then <em>Copy as cURL</em> (bash or cmd) or <em>Copy as PowerShell</em>, and paste it below. Or open that request's <em>Cookies</em> tab and copy the value of <code>__REFRESH_COOKIE__</code>.</li>
</ol>
<p class="tip">Older accounts keep it in <em>Application</em>, <em>Cookies</em>, <code>https://stockbit.com</code>: copy the value of <code>__STORE_COOKIE__</code>.</p>
<p class="tip">idx keeps only the two session tokens from what you paste and discards every other cookie.</p>
<textarea id="paste" placeholder="Copied cURL, cookie value, or __STORE_COOKIE__ value" spellcheck="false" autocomplete="off" autocapitalize="off"></textarea>
<div class="row">
<button class="btn" id="send">Connect</button>
<button class="btn ghost" id="clip">Paste from clipboard</button>
</div>
</div>
</details>

<p id="status" class="status" role="status" aria-live="polite" hidden></p>
</section>

<section id="done" class="done" hidden aria-live="polite">
<span class="check" aria-hidden="true"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><path d="m20 6.5-10.5 11L4 12"/></svg></span>
<h2>Connected</h2>
<p id="done-msg">Close the Stockbit window you signed in with now, without logging out: logging out there would end idx's session too. Then go back to idx.</p>
</section>

<footer class="foot">
<p>idx keeps only the two tokens Stockbit issues, in a file only you can read. Stockbit replaces the refresh token each time it is used, so the browser you copied it from loses this session once idx refreshes it: sign in from a separate profile or a private window, and close it without logging out.</p>
<p>This page stops listening __MINUTES__ minutes after idx opened it.</p>
</footer>
</main>
<script>
const target = location.origin + location.pathname;
document.getElementById('bookmarklet').href = `javascript:(()=>{const c=document.cookie,m=c.match(/(?:^|;\\s*)__STORE_COOKIE__=([^;]*)/),v=m?m[1]:'';let s='';try{s=decodeURIComponent(v)}catch(e){}if(/"(access|refresh)"/.test(s)){window.open(${JSON.stringify(target)}+'#t='+encodeURIComponent(v));return}if(/"user"/.test(s)||/(?:^|;\\s*)__SIGNED_IN_FLAG_COOKIE__=y/.test(c)){window.open(${JSON.stringify(target)}+'#cookie-only');return}alert('No Stockbit session in this browser: log in to stockbit.com first.')})()`;
const app = document.getElementById('app');
const done = document.getElementById('done');
const statusEl = document.getElementById('status');
const manual = document.getElementById('manual');
const cookieOnly = document.getElementById('cookie-only');
const paste = document.getElementById('paste');
const head = document.querySelector('.head');
const buttons = [document.getElementById('send'), document.getElementById('clip')];
let busy = false;

function setStatus(text, kind) {
  statusEl.hidden = !text;
  statusEl.className = 'status' + (kind ? ' ' + kind : '');
  statusEl.textContent = text || '';
}
function setBusy(value) {
  busy = value;
  for (const button of buttons) { button.disabled = value; }
}
function askForPaste(message) {
  if (message) { setStatus(message, 'err'); }
  manual.open = true;
  paste.focus();
}

async function send(value) {
  const text = (value || '').trim();
  if (busy) { return false; }
  if (!text) { askForPaste('Paste the copied request or cookie first.'); return false; }
  setBusy(true);
  setStatus('Checking the session with Stockbit\u2026', 'pending');
  try {
    const response = await fetch(target, {
      method: 'POST',
      headers: { 'Content-Type': 'text/plain' },
      body: text
    });
    const result = await response.json();
    if (result.ok) {
      setStatus('');
      head.hidden = true;
      app.hidden = true;
      done.hidden = false;
      return true;
    }
    setStatus(result.message, 'err');
  } catch (error) {
    setStatus('Could not reach idx: ' + error, 'err');
  } finally {
    setBusy(false);
  }
  return false;
}

document.getElementById('send').addEventListener('click', () => send(paste.value));
document.getElementById('clip').addEventListener('click', async () => {
  try {
    send(await navigator.clipboard.readText());
  } catch (error) {
    askForPaste('The browser blocked the clipboard. Paste the value into the box instead.');
  }
});
paste.addEventListener('keydown', (event) => {
  if (event.key === 'Enter' && !event.shiftKey) {
    event.preventDefault();
    send(paste.value);
  }
});
if (location.hash === '#cookie-only') {
  history.replaceState(null, '', location.pathname);
  cookieOnly.hidden = false;
  askForPaste('');
} else if (location.hash.startsWith('#t=')) {
  const value = decodeURIComponent(location.hash.slice(3));
  history.replaceState(null, '', location.pathname);
  send(value).then((ok) => {
    if (!ok) { paste.value = value; manual.open = true; }
  });
}
</script>
</body></html>
"#;

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::{Ipv4Addr, TcpStream};

    use super::*;

    fn local_page() -> LoginPage {
        LoginPage::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)), None).unwrap()
    }

    fn request(url: &str, method: &str, body: &str) -> (u16, String) {
        request_with(url, method, body, "")
    }

    fn request_with(url: &str, method: &str, body: &str, headers: &str) -> (u16, String) {
        let rest = url.trim_start_matches("http://");
        let (authority, path) = rest.split_once('/').expect("path");
        let mut stream = TcpStream::connect(authority).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(
            stream,
            "{method} /{path} HTTP/1.1\r\nHost: {authority}\r\n{headers}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut raw = String::new();
        stream.read_to_string(&mut raw).unwrap();
        let status = raw
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .expect("status");
        let body = raw.split("\r\n\r\n").nth(1).unwrap_or_default().to_string();
        (status, body)
    }

    /// Two pastes at once are checked one at a time, and the second is not
    /// checked at all once the first is accepted.
    #[test]
    fn concurrent_pastes_are_checked_once() {
        let page = local_page();
        let url = page.url();
        let checks = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = checks.clone();
        let handle = std::thread::spawn(move || {
            page.wait(Duration::from_secs(10), move |_| {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(300));
                Ok(())
            })
        });
        std::thread::sleep(Duration::from_millis(100));
        let clients: Vec<_> = (0..2)
            .map(|_| {
                let url = url.clone();
                std::thread::spawn(move || request(&url, "POST", "good"))
            })
            .collect();
        for client in clients {
            let (status, body) = client.join().unwrap();
            assert_eq!(status, 200);
            assert!(body.contains("\"ok\":true"), "{body}");
        }
        handle.join().unwrap().unwrap();
        assert_eq!(checks.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn serves_the_page_only_with_the_secret_and_accepts_a_good_paste() {
        let page = local_page();
        let url = page.url();
        let bad = url.replace(&page.secret, "not-the-secret");

        let handle = std::thread::spawn(move || {
            let verify = |paste: &str| match paste.trim() {
                "good" => Ok(()),
                _ => Err(IdxError::InvalidInput("not a Stockbit session".to_string())),
            };
            page.wait(Duration::from_secs(10), verify)
        });
        std::thread::sleep(Duration::from_millis(100));

        assert_eq!(request(&bad, "GET", "").0, 404);
        let (status, html) = request(&url, "GET", "");
        assert_eq!(status, 200);
        assert!(html.contains("Connect Stockbit to idx"));
        assert!(
            html.contains("const target = location.origin + location.pathname;"),
            "the page posts to and bookmarks the address the browser reached it at"
        );
        assert!(
            html.contains("JSON.stringify(target)}+'#t='"),
            "the bookmarklet hands the cookie over in a fragment, not a query string"
        );
        assert!(
            !html.contains("127.0.0.1"),
            "the page names no address of its own: {html}"
        );

        let (status, body) = request(&url, "POST", "nonsense");
        assert_eq!(status, 200);
        assert!(body.contains("\"ok\":false"), "{body}");

        let (status, body) = request(&url, "POST", "good");
        assert_eq!(status, 200);
        assert!(body.contains("\"ok\":true"), "{body}");
        handle.join().unwrap().expect("accepted");
    }

    /// The CSP allows no fetch of its own, so a stray asset would fail
    /// silently; the page also has to keep the two entry points the docs name.
    #[test]
    fn the_page_is_self_contained_and_keeps_both_entry_points() {
        let page = page_html(Duration::from_secs(900));
        for forbidden in ["<script src", "<link", "@import", "url(http"] {
            assert!(!page.contains(forbidden), "page needs {forbidden}");
        }
        assert_eq!(
            page.matches("https://").count(),
            2,
            "one link out, and the cookie path spelled out"
        );
        for url in page.split("https://").skip(1) {
            assert!(
                url.starts_with("stockbit.com"),
                "page links somewhere else: {}",
                &url[..url.len().min(40)]
            );
        }
        assert!(page.contains("https://stockbit.com/symbol/BBCA"));
        assert!(page.contains("Send my Stockbit session"));
        assert!(page.contains("Paste from clipboard"));
        assert!(!page.contains("__"), "every placeholder is filled");
    }

    #[test]
    fn test_page_html_sends_a_cookie_only_account_to_the_copy_steps() {
        let page = page_html(Duration::from_secs(900));
        assert!(
            page.contains("+'#cookie-only'") && page.contains("location.hash === '#cookie-only'"),
            "a store without tokens brings the user back to copy the session by hand"
        );
        for named in [
            API_HOST,
            REFRESH_COOKIE,
            STORE_COOKIE,
            SIGNED_IN_FLAG_COOKIE,
        ] {
            assert!(page.contains(named), "the page names {named}");
        }
        for step in ["Copy as cURL", "Copy as PowerShell", "without logging out"] {
            assert!(page.contains(step), "{step}");
        }
    }

    /// A value pasted in the terminal goes through the same check as the
    /// page's: a refused one keeps the wait going, a good one ends it.
    #[test]
    fn a_terminal_paste_ends_the_wait_like_the_page_does() {
        let page = local_page();
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send("nonsense".to_string()).unwrap();
        tx.send("good".to_string()).unwrap();
        let checks = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = checks.clone();
        page.wait_with(Duration::from_secs(10), Some(&rx), move |paste| {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            match paste {
                "good" => Ok(()),
                _ => Err(IdxError::InvalidInput("not a Stockbit session".to_string())),
            }
        })
        .expect("accepted");
        assert_eq!(checks.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[test]
    fn times_out_without_a_paste() {
        let page = local_page();
        let started = Instant::now();
        let err = page
            .wait(Duration::from_millis(150), |_| {
                Err(IdxError::InvalidInput("no".to_string()))
            })
            .unwrap_err();
        assert!(err.to_string().contains("timed out"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// Browsers open idle preconnects; one must not delay the page.
    #[test]
    fn an_idle_connection_does_not_delay_the_page() {
        let page = local_page();
        let url = page.url();
        let handle = std::thread::spawn(move || {
            page.wait(Duration::from_secs(10), |_| {
                Err(IdxError::InvalidInput("not a Stockbit session".to_string()))
            })
        });
        std::thread::sleep(Duration::from_millis(100));

        let rest = url.trim_start_matches("http://");
        let (authority, _) = rest.split_once('/').unwrap();
        let silent_like_chrome_preconnects: Vec<TcpStream> = (0..2)
            .map(|_| TcpStream::connect(authority).unwrap())
            .collect();
        std::thread::sleep(Duration::from_millis(100));

        let started = Instant::now();
        let (status, _) = request(&url, "GET", "");
        assert_eq!(status, 200);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "page waited {:?} behind idle connections",
            started.elapsed()
        );
        drop(silent_like_chrome_preconnects);
        drop(handle);
    }

    #[test]
    fn a_public_url_replaces_the_address_and_the_forward() {
        let public = PublicUrl::parse("https://idx.example.ts.net/stockbit/").unwrap();
        let page =
            LoginPage::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)), Some(public)).unwrap();
        assert_eq!(
            page.url(),
            format!("https://idx.example.ts.net/stockbit/login/{}", page.secret)
        );
        assert_eq!(page.forward(), None, "nothing to forward to a public URL");
        assert!(!page.open_to_network());

        let local = local_page();
        assert!(local.url().starts_with("http://127.0.0.1:"));
        assert!(local.forward().unwrap().starts_with("ssh -L "));
    }

    #[test]
    fn a_proxy_that_keeps_its_path_prefix_still_reaches_the_page() {
        let page = local_page();
        let direct = page.url();
        let prefixed = direct.replace("/login/", "/stockbit/login/");
        let guessed = direct.replace("/login/", "/login/x");
        let handle = std::thread::spawn(move || {
            page.wait(Duration::from_secs(10), |_| {
                Err(IdxError::InvalidInput("no".to_string()))
            })
        });
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(request(&prefixed, "GET", "").0, 200);
        assert_eq!(request(&guessed, "GET", "").0, 404);
        drop(handle);
    }

    #[test]
    fn a_paste_sent_from_another_site_is_refused_unchecked() {
        let public = PublicUrl::parse("https://idx.example.ts.net").unwrap();
        let page =
            LoginPage::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)), Some(public)).unwrap();
        let url = format!("http://{}{}", page.listen(), page.path());
        let checks = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = checks.clone();
        let handle = std::thread::spawn(move || {
            page.wait(Duration::from_secs(10), move |_| {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Err(IdxError::InvalidInput("not a Stockbit session".to_string()))
            })
        });
        std::thread::sleep(Duration::from_millis(100));

        for foreign in [
            "Sec-Fetch-Site: cross-site\r\n",
            "Sec-Fetch-Site: same-site\r\n",
            "Origin: https://evil.example\r\n",
        ] {
            let (status, body) = request_with(&url, "POST", "x", foreign);
            assert_eq!(status, 403, "{foreign}{body}");
            assert!(body.contains("another site"), "{body}");
        }
        assert_eq!(checks.load(std::sync::atomic::Ordering::SeqCst), 0);

        for own in [
            "Sec-Fetch-Site: same-origin\r\nOrigin: https://whatever.example\r\n",
            "Origin: https://idx.example.ts.net\r\n",
            "",
        ] {
            let (status, body) = request_with(&url, "POST", "x", own);
            assert_eq!(status, 200, "{own}{body}");
        }
        assert_eq!(checks.load(std::sync::atomic::Ordering::SeqCst), 3);
        drop(handle);
    }

    #[test]
    fn an_origin_that_matches_the_host_header_is_the_page_itself() {
        let request = |origin: &str| Request {
            method: "POST".to_string(),
            path: "/login/x".to_string(),
            headers: vec![
                ("host".to_string(), "vm.tail.ts.net:8443".to_string()),
                ("origin".to_string(), origin.to_string()),
            ],
            body: String::new(),
        };
        assert!(request("https://VM.tail.ts.net:8443").is_same_origin(None));
        assert!(!request("https://vm.tail.ts.net").is_same_origin(None));
    }

    #[test]
    fn listen_addresses_and_public_urls_are_checked_before_use() {
        let listen = |raw: &str| parse_listen(raw, 7878).map(|addr| addr.to_string());
        assert_eq!(listen("0.0.0.0:9000").unwrap(), "0.0.0.0:9000");
        assert_eq!(listen("100.64.0.7").unwrap(), "100.64.0.7:7878");
        assert_eq!(listen("[::1]:9000").unwrap(), "[::1]:9000");
        assert_eq!(listen("::").unwrap(), "[::]:7878");
        assert!(listen("not an address").is_err());

        let url = |raw: &str| PublicUrl::parse(raw).map(|url| url.as_str().to_string());
        assert_eq!(
            url(" https://idx.example.com/ ").unwrap(),
            "https://idx.example.com"
        );
        assert_eq!(
            PublicUrl::parse("http://10.0.0.5:7878/idx")
                .unwrap()
                .authority(),
            "10.0.0.5:7878"
        );
        for bad in [
            "idx.example.com",
            "https://",
            "https://a.example/?x=1",
            "https://a.example/#f",
            "https://a.example/\"><script>",
        ] {
            assert!(url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn every_page_gets_its_own_unguessable_secret() {
        let (first, second) = (random_secret().unwrap(), random_secret().unwrap());
        assert_eq!(first.len(), SECRET_BYTES * 2);
        assert!(first.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(first, second);
    }

    mod properties {
        use proptest::prelude::*;

        use super::super::*;

        struct Counted<'a> {
            bytes: &'a [u8],
            read: usize,
        }

        impl Read for Counted<'_> {
            fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
                let n = self.bytes.read(into)?;
                self.read += n;
                Ok(n)
            }
        }

        fn request(headers: Vec<(&str, String)>) -> Request {
            Request {
                method: "POST".to_string(),
                path: "/login/x".to_string(),
                headers: headers
                    .into_iter()
                    .map(|(name, value)| (name.to_string(), value))
                    .collect(),
                body: String::new(),
            }
        }

        fn authority() -> impl Strategy<Value = String> {
            "[a-z]{1,8}(\\.[a-z]{2,5}){0,2}(:[1-9][0-9]{1,3})?"
        }

        proptest! {
            #[test]
            fn any_bytes_are_a_request_or_nothing_within_the_size_cap(
                bytes in proptest::collection::vec(any::<u8>(), 0..3 * MAX_BODY),
            ) {
                let mut stream = Counted { bytes: &bytes, read: 0 };
                let request = read_request(&mut stream);
                prop_assert!(stream.read <= 2 * (MAX_BODY + 2048), "read {}", stream.read);
                if let Some(request) = request {
                    prop_assert!(request.body.len() <= 3 * MAX_BODY);
                }
            }

            #[test]
            fn a_well_formed_request_is_read_back_as_sent(
                method in "(GET|POST)",
                path in "/[a-z0-9/]{0,40}",
                query in "(\\?[a-z=&]{0,12})?",
                origin in authority(),
                body in "[ -~]{0,200}",
            ) {
                let raw = format!(
                    "{method} {path}{query} HTTP/1.1\r\nHost: h\r\nOrigin: https://{origin}\r\n\
                     Content-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let request = read_request(&mut raw.as_bytes()).expect("a request");
                prop_assert_eq!(request.header("origin").unwrap(), format!("https://{origin}"));
                prop_assert_eq!(request.method, method);
                prop_assert_eq!(request.path, path);
                prop_assert_eq!(request.body, body);
            }

            #[test]
            fn only_a_path_ending_in_the_whole_secret_reaches_the_page(
                secret in "[0-9a-f]{32}",
                prefix in "(/[a-z0-9]{1,8}){0,3}",
                other in "[ -~]{0,60}",
            ) {
                let site = Site {
                    path: format!("/login/{secret}"),
                    html: String::new(),
                    public_authority: None,
                };
                let serves = |path: String| site.serves(&path);
                let behind_a_prefix = format!("{prefix}/login/{secret}");
                prop_assert!(serves(behind_a_prefix));
                prop_assert_eq!(site.serves(&other), other.ends_with(&site.path));
                for cut in 1..secret.len() {
                    let truncated = format!("/login/{}", &secret[..cut]);
                    prop_assert!(!serves(truncated));
                }
                let (slashed, longer) = (format!("/login/{secret}/"), format!("/login/{secret}x"));
                prop_assert!(!serves(slashed));
                prop_assert!(!serves(longer));
            }

            #[test]
            fn a_browser_that_says_another_site_is_never_let_through(
                site in "[a-z-]{0,12}",
                origin in authority(),
                host in authority(),
                public in proptest::option::of(authority()),
            ) {
                prop_assume!(site != "same-origin");
                let foreign = request(vec![
                    ("sec-fetch-site", site),
                    ("origin", format!("https://{origin}")),
                    ("host", host),
                ]);
                prop_assert!(!foreign.is_same_origin(public.as_deref()));
            }

            #[test]
            fn without_fetch_metadata_the_origin_must_be_the_page(
                origin in authority(),
                host in authority(),
                public in proptest::option::of(authority()),
                scheme in "(http|https)",
            ) {
                let known = [Some(host.as_str()), public.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|known| known.eq_ignore_ascii_case(&origin));
                let sent = request(vec![
                    ("origin", format!("{scheme}://{origin}")),
                    ("host", host.clone()),
                ]);
                prop_assert_eq!(sent.is_same_origin(public.as_deref()), known);
                let upper = request(vec![
                    ("origin", format!("{scheme}://{}", host.to_uppercase())),
                    ("host", host),
                ]);
                prop_assert!(upper.is_same_origin(None), "hosts compare without case");
            }

            #[test]
            fn an_accepted_public_url_is_a_plain_link_prefix(raw in "\\PC{0,80}") {
                if let Ok(url) = PublicUrl::parse(&raw) {
                    let text = url.as_str();
                    prop_assert!(text.starts_with("http://") || text.starts_with("https://"));
                    prop_assert!(!text.ends_with('/'));
                    prop_assert!(!url.authority().is_empty());
                    prop_assert!(text.chars().all(|c| c.is_ascii_graphic()
                        && !matches!(c, '?' | '#' | '"' | '\'' | '<' | '>' | '\\')));
                    prop_assert_eq!(PublicUrl::parse(text).unwrap(), url);
                }
            }

            #[test]
            fn every_proxy_address_form_is_accepted_and_kept(
                scheme in "(http|https)",
                host in authority(),
                path in "(/[a-zA-Z0-9._~-]{1,10}){0,3}",
                slashes in "/{0,3}",
            ) {
                let url = PublicUrl::parse(&format!(" {scheme}://{host}{path}{slashes} ")).unwrap();
                prop_assert_eq!(url.as_str(), format!("{scheme}://{host}{path}"));
                prop_assert_eq!(url.authority(), host);
            }

            #[test]
            fn any_ip_and_port_is_a_listen_address(
                ip in any::<std::net::IpAddr>(),
                port in any::<u16>(),
                default_port in any::<u16>(),
            ) {
                let with_port = SocketAddr::new(ip, port);
                prop_assert_eq!(parse_listen(&with_port.to_string(), default_port).unwrap(), with_port);
                prop_assert_eq!(
                    parse_listen(&format!(" {ip} "), default_port).unwrap(),
                    SocketAddr::new(ip, default_port)
                );
            }
        }
    }
}
