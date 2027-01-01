//! A short-lived loopback endpoint for the bundled settings page. No static
//! file serving, command invocation or external connections.
use crate::{
    config_store,
    model::{self, Config},
    sync,
};
use serde_json::json;
use std::{
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    os::windows::io::AsRawSocket,
    ptr::null_mut,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Networking::WinSock::{WSAGetLastError, WSAPoll, POLLRDNORM, WSAPOLLFD},
    Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG},
    UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
};

const HTML: &str = include_str!("../ui/settings.html");
const HEADER_LIMIT: usize = 16 * 1024;
const HEADERS_TOO_LARGE: &str = "431 Request Header Fields Too Large";
const LIMIT: usize = 1024 * 1024;
const IDLE: Duration = Duration::from_secs(30 * 60);
const TIMEOUT: Duration = Duration::from_secs(5);

struct Session {
    host: String,
    base: String,
    last: Mutex<Instant>,
}

pub(crate) fn token() -> Result<String, String> {
    let mut bytes = [0u8; 24];
    let status = unsafe {
        BCryptGenRandom(
            null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status < 0 {
        return Err("无法创建临时设置会话".into());
    }
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn run(open_browser: bool, open_effects: bool) -> Result<(), String> {
    let mut install = crate::install::InstallSignal::new();
    if install.requested() {
        return Ok(());
    }
    let listener =
        TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("无法启动本机设置服务：{e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let session = Arc::new(Session {
        host: listener
            .local_addr()
            .map_err(|e| e.to_string())?
            .to_string(),
        base: format!("/{}/", token()?),
        last: Mutex::new(Instant::now()),
    });
    let tab = if open_effects { "#effects" } else { "" };
    let url = format!("http://{}{}{tab}", session.host, session.base);
    if open_browser {
        let wide: Vec<_> = url.encode_utf16().chain([0]).collect();
        let launch = unsafe {
            ShellExecuteW(
                null_mut(),
                std::ptr::null(),
                wide.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if launch as isize <= 32 {
            return Err("无法打开系统默认浏览器".into());
        }
    } else {
        let mut out = io::stdout().lock();
        writeln!(out, "{url}")
            .and_then(|_| out.flush())
            .map_err(|e| e.to_string())?;
    }
    listen(listener, session, || install.requested())
}

fn listen(
    listener: TcpListener,
    session: Arc<Session>,
    mut stop: impl FnMut() -> bool,
) -> Result<(), String> {
    // Close the listener before waiting for accepted requests, especially saves.
    thread::scope(|scope| {
        while !stop() && session.last.lock().map_err(|_| "设置会话已结束")?.elapsed() < IDLE
        {
            match listener.accept() {
                Ok((socket, addr))
                    if addr.ip().is_loopback() && Arc::strong_count(&session) <= 6 =>
                {
                    // A browser might pre-open an idle connection. Don't let it stall
                    // the request carrying the actual page or its state.
                    let s = Arc::clone(&session);
                    scope.spawn(move || {
                        let _ = serve(socket, &s);
                    });
                }
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    // Wake on a new connection, or periodically for shutdown/idle expiry.
                    let mut poll = WSAPOLLFD {
                        fd: listener.as_raw_socket() as usize,
                        events: POLLRDNORM,
                        revents: 0,
                    };
                    if unsafe { WSAPoll(&mut poll, 1, 250) } < 0 {
                        return Err(
                            io::Error::from_raw_os_error(unsafe { WSAGetLastError() }).to_string()
                        );
                    }
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        drop(listener);
        Ok(())
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Request {
    Page,
    State,
    Save { length: usize, revision: String },
}

fn parse_headers(raw: &[u8], s: &Session) -> Result<Request, &'static str> {
    // Count the terminating CRLF pair even when the last read also contains the body.
    if raw.len() > HEADER_LIMIT - 4 {
        return Err(HEADERS_TOO_LARGE);
    }
    let invalid = "400 Bad Request";
    let forbidden = "403 Forbidden";
    let mut lines = std::str::from_utf8(raw).map_err(|_| invalid)?.split("\r\n");
    let mut words = lines.next().ok_or(invalid)?.split(' ');
    let method = words.next().ok_or(invalid)?;
    let path = words.next().ok_or(invalid)?;
    if words.next() != Some("HTTP/1.1") || words.next().is_some() {
        return Err(invalid);
    }
    let route = path.strip_prefix(&s.base).ok_or("404 Not Found")?;
    let (mut host, mut origin, mut length, mut content_type) = (None, None, None, None);
    let mut if_match = None;
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(invalid)?;
        if name.is_empty() || name.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(invalid);
        }
        let field = match name.to_ascii_lowercase().as_str() {
            "host" => &mut host,
            "origin" => &mut origin,
            "content-length" => &mut length,
            "content-type" => &mut content_type,
            "if-match" => &mut if_match,
            "transfer-encoding" | "expect" => return Err(invalid),
            _ => continue,
        };
        if field.replace(value.trim()).is_some() {
            return Err(invalid);
        }
    }
    let expected = format!("http://{}", s.host);
    if host != Some(s.host.as_str()) || origin.is_some_and(|v| v != expected) {
        return Err(forbidden);
    }
    match (method, route) {
        ("GET", "" | "state") if length.unwrap_or("0") == "0" => Ok(if route.is_empty() {
            Request::Page
        } else {
            Request::State
        }),
        ("POST", "save") => {
            if origin.is_none() {
                return Err(forbidden);
            }
            let mime = content_type
                .unwrap_or("")
                .split(';')
                .next()
                .unwrap_or("")
                .trim();
            if !mime.eq_ignore_ascii_case("application/json") {
                return Err("415 Unsupported Media Type");
            }
            let n = length
                .and_then(|v| v.parse::<usize>().ok())
                .ok_or(invalid)?;
            if n > LIMIT {
                return Err("413 Payload Too Large");
            }
            // Only accept a single strong revision, never If-Match: *.
            let revision = if_match
                .ok_or("428 Precondition Required")?
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .filter(|s| {
                    *s == config_store::MISSING
                        || (s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
                })
                .ok_or(invalid)?;
            Ok(Request::Save {
                length: n,
                revision: revision.into(),
            })
        }
        _ => Err("404 Not Found"),
    }
}

enum Response {
    Page,
    Json(serde_json::Value),
    Empty,
}

fn respond(socket: &mut TcpStream, code: &str, response: Response) -> io::Result<()> {
    let (mime, body, policy) = match response {
        Response::Page => {
            // Authorize only the two bundled blocks. Never reuse the session URL token.
            let nonce = token().map_err(io::Error::other)?;
            let policy = format!(
                "script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; img-src data:; connect-src 'self'"
            );
            ("text/html", HTML.replace("__WHEEL_NONCE__", &nonce), policy)
        }
        Response::Json(value) => ("application/json", value.to_string(), String::new()),
        Response::Empty => ("text/plain", String::new(), String::new()),
    };
    let header = format!(
        "HTTP/1.1 {code}\r\nContent-Type: {mime}; charset=utf-8\r\nContent-Length: {}\r\n\
           Connection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
           Referrer-Policy: same-origin\r\nCross-Origin-Resource-Policy: same-origin\r\n\
           Content-Security-Policy: default-src 'none'; base-uri 'none'; frame-ancestors 'none'; \
           form-action 'none'; {policy}\r\n\r\n",
        body.len()
    );
    socket.write_all(header.as_bytes())?;
    socket.write_all(body.as_bytes())
}

fn submitted_config(body: &[u8]) -> Result<Config, String> {
    // Config::read permits missing fields for old versions on disk. The bundled
    // settings editor always submits a full snapshot, never a reset via {}.
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| "设置格式错误".to_string())?;
    let current = json!(Config::default());
    if current
        .as_object()
        .unwrap()
        .keys()
        .any(|k| value.get(k).is_none())
    {
        return Err("设置不完整，请刷新页面后重试".into());
    }
    let config: Config = serde_json::from_value(value).map_err(|_| "设置格式错误".to_owned())?;
    config.validate()?;
    Ok(config)
}

fn serve(mut socket: TcpStream, s: &Session) -> io::Result<()> {
    socket.set_nonblocking(false)?;
    socket.set_nodelay(true)?;
    socket.set_write_timeout(Some(TIMEOUT))?;
    let start = Instant::now();
    let mut buf = Vec::with_capacity(4096);
    let mut packet = [0u8; 4096];
    let mut read = |socket: &mut TcpStream, buf: &mut Vec<u8>| -> io::Result<()> {
        let time = TIMEOUT
            .checked_sub(start.elapsed())
            .ok_or(io::ErrorKind::TimedOut)?;
        socket.set_read_timeout(Some(time))?;
        let n = socket.read(&mut packet)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        buf.extend_from_slice(&packet[..n]);
        Ok(())
    };
    let offset = loop {
        let from = buf.len().saturating_sub(3);
        read(&mut socket, &mut buf)?;
        if let Some(i) = buf[from..].windows(4).position(|w| w == b"\r\n\r\n") {
            break from + i;
        }
        if buf.len() >= HEADER_LIMIT {
            return respond(&mut socket, HEADERS_TOO_LARGE, Response::Empty);
        }
    };
    let req = match parse_headers(&buf[..offset], s) {
        Ok(r) => r,
        Err(status) => return respond(&mut socket, status, Response::Empty),
    };
    if let Ok(mut last) = s.last.lock() {
        *last = Instant::now();
    }
    match req {
        Request::Page => respond(&mut socket, "200 OK", Response::Page),
        Request::State => {
            let state = match config_store::load() {
                Ok(c) => c,
                Err(error) => {
                    return respond(
                        &mut socket,
                        "500 Internal Server Error",
                        Response::Json(json!({"ok":false,"error":error})),
                    )
                }
            };
            let (bindings, source) = sync::read_bindings();
            let mut catalog = model::catalog(&bindings, true);
            let (effects_live, templates_live, page) = sync::settings_library(&mut catalog);
            let actions: Vec<_> = catalog.into_values().collect();
            respond(
                &mut socket,
                "200 OK",
                Response::Json(json!({
                    "config": state.config,
                    "revision": state.revision,
                    "defaults": Config::default(),
                    "actions": actions,
                    "source": source,
                    "page": page,
                    "effects_live": effects_live,
                    "templates_live": templates_live,
                })),
            )
        }
        Request::Save { length, revision } => {
            let body = offset + 4;
            while buf.len() < body + length {
                read(&mut socket, &mut buf)?;
            }
            let result = submitted_config(&buf[body..body + length]).and_then(|config| {
                let bytes = serde_json::to_vec_pretty(&config).map_err(|_| "设置格式错误")?;
                config_store::commit(&revision, Some(&bytes), |_| Ok(()))
            });
            match result {
                Ok(revision) => respond(
                    &mut socket,
                    "200 OK",
                    Response::Json(json!({"ok":true,"error":"","revision":revision})),
                ),
                Err(error) if error == config_store::CONFLICT => respond(
                    &mut socket,
                    "412 Precondition Failed",
                    Response::Json(
                        json!({"ok":false,"error":"设置已在其他地方更新。本页修改已保留，请先导出备份，再重新加载页面核对。"}),
                    ),
                ),
                Err(error) => respond(
                    &mut socket,
                    "400 Bad Request",
                    Response::Json(json!({"ok":false,"error":error})),
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(raw: &str) -> Result<Request, &'static str> {
        parse_headers(
            raw.as_bytes(),
            &Session {
                host: "127.0.0.1:1234".into(),
                base: "/test/".into(),
                last: Mutex::new(Instant::now()),
            },
        )
    }
    #[test]
    fn shutdown_drains_an_accepted_save_before_returning() {
        use std::sync::mpsc::{channel, RecvTimeoutError};
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let host = listener.local_addr().unwrap();
        let mut client = TcpStream::connect(host).unwrap();
        client.set_read_timeout(Some(TIMEOUT)).unwrap();
        let session = Arc::new(Session {
            host: host.to_string(),
            base: "/test/".into(),
            last: Mutex::new(Instant::now()),
        });
        // Deliberately invalid JSON exercises the HTTP response without writing any settings.
        write!(
            client,
            "POST /test/save HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\n\
             Content-Type: application/json\r\nIf-Match: \"missing\"\r\nContent-Length: 1\r\n\r\n"
        )
        .unwrap();
        let (tx, rx) = channel();
        let accepted = Arc::downgrade(&session);
        let worker = thread::spawn(move || {
            listen(listener, session, || {
                if accepted.strong_count() > 1 {
                    tx.send("stopping").unwrap();
                    true
                } else {
                    false
                }
            })
            .unwrap();
            tx.send("finished").unwrap();
        });
        assert_eq!(rx.recv_timeout(TIMEOUT).unwrap(), "stopping");
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(40)),
            Err(RecvTimeoutError::Timeout)
        );
        client.write_all(b"!").unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 400 Bad Request\r\n"));
        assert_eq!(rx.recv_timeout(TIMEOUT).unwrap(), "finished");
        worker.join().unwrap();
    }
    #[test]
    fn settings_snapshot_is_complete() {
        assert!(submitted_config(b"{}").is_err());
        let encoded = serde_json::to_vec(&Config::default()).unwrap();
        assert!(submitted_config(&encoded).is_ok());
        // Loading a legacy file is supported. A stale browser snapshot must
        // not be allowed to silently overwrite names, snippets or appearance.
        for missing in ["aliases", "snippets", "theme"] {
            let mut old = json!(Config::default());
            old.as_object_mut().unwrap().remove(missing);
            assert!(submitted_config(&serde_json::to_vec(&old).unwrap()).is_err());
        }
    }
    #[test]
    fn submitted_appearance_checks_theme_and_radius() {
        let mut input = json!(Config::default());
        let submit = |v: &serde_json::Value| submitted_config(&serde_json::to_vec(v).unwrap());
        for (theme, radius) in [
            ("amber", 160),
            ("mint", 200),
            ("blue", 245),
            ("violet", 300),
        ] {
            input["theme"] = json!(theme);
            input["radius"] = json!(radius);
            let cfg = submit(&input).unwrap();
            assert_eq!(cfg.theme, theme);
            assert_eq!(cfg.radius, radius);
        }
        for radius in [159, 301] {
            input["radius"] = json!(radius);
            assert!(submit(&input).is_err());
        }
        input["radius"] = json!(200);
        for bad in [json!(""), json!("Amber"), json!("unknown"), json!(null)] {
            input["theme"] = bad;
            assert!(submit(&input).is_err());
        }
    }
    #[test]
    fn submitted_content_rejects_unknown_fields_and_invalid_references() {
        let mut input = json!(Config::default());
        input["layouts"]["edit"][0] = json!("text:sample");
        let submit = |v: &serde_json::Value| submitted_config(&serde_json::to_vec(v).unwrap());
        assert!(submit(&input).is_err());
        input["snippets"]["text:sample"] = json!({"name":"路径","value":"  F:\\剪辑素材  "});
        let config = submit(&input).unwrap();
        assert_eq!(config.snippets["text:sample"].value, "  F:\\剪辑素材  ");
        input["snippets"]["text:sample"]["value"] = json!("do not log\ntext");
        assert!(!submit(&input).unwrap_err().contains("do not log"));
        input["snippets"]["text:sample"] = json!({"name":"样例","value":"正文","enter":true});
        assert!(submit(&input).is_err());
    }
    #[test]
    fn header_limit_includes_the_terminator() {
        let mut raw = String::from("GET /test/state HTTP/1.1\r\nHost: 127.0.0.1:1234\r\nX-Test: ");
        raw.push_str(&"a".repeat(HEADER_LIMIT - 4 - raw.len()));
        assert_eq!(parse(&raw), Ok(Request::State));
        raw.push('a');
        assert_eq!(parse(&raw), Err(HEADERS_TOO_LARGE));
    }
    #[test]
    fn same_origin_settings() {
        assert_eq!(
            parse("GET /test/ HTTP/1.1\r\nHost: 127.0.0.1:1234"),
            Ok(Request::Page)
        );
        assert_eq!(
            parse("GET /test/state HTTP/1.1\r\nHost: 127.0.0.1:1234"),
            Ok(Request::State)
        );
        let headers = "POST /test/save HTTP/1.1\r\nHost: 127.0.0.1:1234\r\nOrigin: http://127.0.0.1:1234\r\nContent-Type: application/json\r\nContent-Length: 16";
        assert_eq!(parse(headers), Err("428 Precondition Required"));
        for tag in [
            "*",
            "missing",
            "W/\"missing\"",
            "\"missing\", \"missing\"",
            "\"\"",
        ] {
            assert!(parse(&format!("{headers}\r\nIf-Match: {tag}")).is_err());
        }
        let save = format!("{headers}\r\nIf-Match: \"missing\"");
        assert!(parse(&format!("{save}\r\nif-match: \"missing\"")).is_err());
        assert_eq!(
            parse(&save),
            Ok(Request::Save {
                length: 16,
                revision: "missing".into()
            })
        );
        assert!(parse(&save.replace("/test/", "/")).is_err());
        assert!(parse(&save.replace("http://127.0.0.1", "http://localhost")).is_err());
        assert!(parse(&save.replace("Host: 127.0.0.1", "Host: localhost")).is_err());
        assert!(parse(&save.replace("Origin:", "Missing:")).is_err());
        assert!(parse(&save.replace("application/json", "text/plain")).is_err());
        assert!(parse(&save.replace("16", "9999999")).is_err());
    }
}
