use crate::{rows, txt};
use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};

fn atom(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}
fn address(host: &Value, port: &Value) -> Option<String> {
    let host = host.as_str()?;
    let port = u16::try_from(port.as_u64()?).ok()?;
    (atom(host) && port != 0).then(|| format!("{host}:{port}"))
}

// The match pane can show readiness without formatting the token on each frame.
pub fn connect_target(s: &Value) -> Option<(String, String)> {
    let token = s["my_match_token"].as_str()?;
    if s["status"] != "active" || !atom(token) {
        return None;
    }
    let addr = address(&s["server_host"], &s["server_port"])?;
    let proxy = match rows(&s["my_routes"])
        .iter()
        .find(|r| r["key"] == txt(&s["my_route"]))
    {
        Some(r) if r["host"].is_string() => address(&r["host"], &r["port"])?,
        _ => "\"\"".into(),
    };
    Some((addr, proxy))
}

// Keep this in step with frontend/src/lib/connectCommand.ts. The private
// command goes only to the clipboard, never to the terminal or a shell.
pub fn connect(s: &Value) -> Option<String> {
    let (addr, proxy) = connect_target(s)?;
    let token = s["my_match_token"].as_str()?;
    Some(format!(
        "setinfo qwleague_token {token}; spectator 0; cl_proxyaddr {proxy}; connect {addr}"
    ))
}
pub fn qtv(game: &Value) -> Option<String> {
    let server = address(&game["qtv_host"], &game["qtv_port"])?;
    Some(format!(
        "qtvplay {}@{server}",
        game["qtv_stream_id"].as_u64()?
    ))
}
pub fn copy(value: &str) -> bool {
    let tools: &[(&str, &[&str])] = if cfg!(windows) {
        &[("C:\\Windows\\System32\\clip.exe", &[])]
    } else if cfg!(target_os = "macos") {
        &[("/usr/bin/pbcopy", &[])]
    } else {
        &[
            ("/mnt/c/Windows/System32/clip.exe", &[]),
            ("wl-copy", &[]),
            ("xclip", &["-selection", "clipboard"]),
        ]
    };
    for (program, args) in tools {
        if let Ok(mut child) = Command::new(program)
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            let wrote = child
                .stdin
                .take()
                .unwrap()
                .write_all(value.as_bytes())
                .is_ok();
            if child.wait().is_ok_and(|s| s.success()) && wrote {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_copy_a_valid_active_command() {
        let mut game = json!({"status":"active","my_match_token":"u7-a_b","server_host":"se.example","server_port":27500});
        assert_eq!(
            connect(&game).unwrap(),
            "setinfo qwleague_token u7-a_b; spectator 0; cl_proxyaddr \"\"; connect se.example:27500"
        );
        game["my_routes"] = json!([{"key":"r:se","host":"proxy.example","port":30000}]);
        game["my_route"] = "r:se".into();
        assert!(
            connect(&game)
                .unwrap()
                .contains("cl_proxyaddr proxy.example:30000;")
        );
        game["server_host"] = "bad; quit".into();
        assert!(connect(&game).is_none());
    }
}
