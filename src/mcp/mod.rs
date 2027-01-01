//! Local MCP server. Only an approved, locally previewed diff can be saved.
mod backups;
mod catalog;
mod changes;
mod tools;

use crate::install::InstallSignal;
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, Read, Write},
    sync::mpsc,
    thread,
    time::Duration,
};

const PROTOCOLS: [&str; 2] = ["2025-11-25", "2025-06-18"];
const MAX_LINE: usize = 64 * 1024;

#[derive(Default)]
enum Phase {
    #[default]
    New,
    Initializing,
    Ready(changes::Session),
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "error":{"code":code, "message":message}})
}

impl Phase {
    fn receive(&mut self, packet: Value) -> Option<Value> {
        let id = &packet["id"];
        let method = packet["method"].as_str();
        if packet["jsonrpc"] != "2.0" || method.is_none() {
            return Some(error(&Value::Null, -32600, "Invalid Request"));
        }
        let params = &packet["params"];
        let valid_params = packet.get("params").is_none() || params.is_object();
        // Valid notifications never get a response, including unknown ones.
        if packet.get("id").is_none() {
            if method == Some("notifications/initialized")
                && valid_params
                && matches!(self, Self::Initializing)
            {
                *self = Self::Ready(changes::Session::default());
            }
            return None;
        }
        if !(id.is_string() || id.is_i64() || id.is_u64()) {
            return Some(error(&Value::Null, -32600, "Invalid request id"));
        }
        if !valid_params {
            return Some(error(id, -32602, "Invalid params"));
        }
        let result = match method.unwrap() {
            "ping" => json!({}),
            "initialize" if matches!(self, Self::New) => {
                let Some(version) = params["protocolVersion"].as_str() else {
                    return Some(error(id, -32602, "Expected protocolVersion"));
                };
                if !params["capabilities"].is_object()
                    || !params["clientInfo"]["name"].is_string()
                    || !params["clientInfo"]["version"].is_string()
                {
                    return Some(error(id, -32602, "Expected capabilities and clientInfo"));
                }
                *self = Self::Initializing;
                let selected = if PROTOCOLS.contains(&version) {
                    version
                } else {
                    PROTOCOLS[0]
                };
                json!({
                    "protocolVersion": selected,
                    "capabilities": {"tools":{"listChanged":false}},
                    "serverInfo":{"name":"resolve-wheel","version":env!("CARGO_PKG_VERSION")},
                    "instructions":"仅配置轮盘，不执行动作或连接达芬奇。先预览并展示差异，经用户同意再提交同一连接的最新 previewId，提示用户在本机窗口确认。保存后可通过备份预览和撤销。"
                })
            }
            "initialize" => return Some(error(id, -32600, "Already initialized")),
            _ if !matches!(self, Self::Ready(_)) => {
                return Some(error(id, -32002, "Server not initialized"))
            }
            "tools/list" => {
                if params.get("cursor").is_some() {
                    return Some(error(id, -32602, "Unexpected tools cursor"));
                }
                tools::list()
            }
            "tools/call" => match tools::call(
                params,
                match self {
                    Self::Ready(session) => session,
                    _ => unreachable!(),
                },
            ) {
                Ok(value) => value,
                Err(message) => return Some(error(id, -32602, message)),
            },
            _ => return Some(error(id, -32601, "Method not found")),
        };
        Some(json!({"jsonrpc":"2.0", "id":id, "result":result}))
    }
}

// Limit a single request without losing framing on the next line.
fn serve(mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    let mut phase = Phase::New;
    let mut line = Vec::new();
    loop {
        line.clear();
        let count = input
            .by_ref()
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut line)?;
        if count == 0 {
            return Ok(());
        }
        let reply = if count > MAX_LINE {
            if !line.ends_with(b"\n") {
                input.skip_until(b'\n')?;
            }
            error(&Value::Null, -32600, "Request exceeds 64 KiB")
        } else {
            match serde_json::from_slice(&line) {
                Ok(packet) => match phase.receive(packet) {
                    Some(value) => value,
                    None => continue,
                },
                Err(_) => error(&Value::Null, -32700, "Parse error"),
            }
        };
        serde_json::to_writer(&mut output, &reply)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
}

pub fn run() {
    let mut signal = InstallSignal::new();
    if signal.requested() {
        return;
    }
    // A client may keep stdin open and idle for hours. Let an installer stop
    // an idle reader without waiting for another request or EOF.
    let (done, finished) = mpsc::channel();
    thread::spawn(move || {
        let _ = serve(io::stdin().lock(), io::stdout().lock());
        let _ = done.send(());
    });
    while let Err(mpsc::RecvTimeoutError::Timeout) =
        finished.recv_timeout(Duration::from_millis(250))
    {
        if signal.requested() {
            if let Ok(mut stopping) = changes::STOPPING.lock() {
                *stopping = true;
            }
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exchange(input: &[u8]) -> Vec<Value> {
        let mut output = Vec::new();
        serve(input, &mut output).unwrap();
        String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect()
    }

    #[test]
    fn limited_input_resyncs_and_notifications_are_silent() {
        let mut stream = vec![b'x'; MAX_LINE * 2];
        stream.extend_from_slice(b"\n\xff\n");
        stream.extend_from_slice(
            br#"{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":"a","method":"tools/list"}
{"jsonrpc":"2.0","id":0,"method":"ping"}
"#,
        );
        let replies = exchange(&stream);
        assert_eq!(replies.len(), 4);
        assert_eq!(replies[0]["error"]["code"], -32600);
        assert_eq!(replies[1]["error"]["code"], -32700);
        assert_eq!(replies[2]["error"]["code"], -32002);
        assert_eq!(replies[3]["result"], json!({}));
    }

    #[test]
    fn initialization_requires_notification_and_negotiates_supported_version() {
        let mut s = Phase::New;
        let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"unsupported", "capabilities":{}, "clientInfo":{"name":"test","version":"1"}
        }});
        assert_eq!(
            s.receive(init.clone()).unwrap()["result"]["protocolVersion"],
            PROTOCOLS[0]
        );
        let list = json!({"jsonrpc":"2.0","id":2,"method":"tools/list"});
        assert!(s.receive(list.clone()).unwrap()["error"].is_object());
        assert!(s
            .receive(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .is_none());
        assert!(s.receive(list).unwrap()["result"]["tools"].is_array());
        assert!(s.receive(init).unwrap()["error"].is_object());
    }
}
