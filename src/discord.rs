//! Browser sign-in using the QWLeague client handoff.
//! The sign-in listener exists only while F2 → F3 is open. Voice uses the Discord app.
use aws_lc_rs::{digest, rand};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::Value;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

fn random_value() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    rand::fill(&mut bytes).map_err(|_| io::Error::other("Randomness unavailable"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, verifier.as_bytes()))
}

#[cfg(windows)]
pub(crate) fn open_url(url: &str) -> bool {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let address: Vec<_> = url.encode_utf16().chain([0]).collect();
    // SAFETY: this is a NUL-terminated URL, valid for the duration of ShellExecuteW.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            null(),
            address.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    result as isize > 32
}

#[cfg(unix)]
pub(crate) fn open_url(url: &str) -> bool {
    use std::process::{Command, Stdio};
    let programs: &[&str] = if cfg!(target_os = "macos") {
        &["/usr/bin/open"]
    } else if std::path::Path::new("/mnt/c/Windows/explorer.exe").is_file() {
        &["wslview", "/mnt/c/Windows/explorer.exe", "xdg-open"]
    } else {
        &["xdg-open"]
    };
    for program in programs {
        if let Ok(mut child) = Command::new(program)
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return true;
        }
    }
    false
}

// The API supplies the signed-in player's team channel. Never hand a
// generic server-provided URL to the operating system.
pub fn voice_link(session: &Value) -> Option<&str> {
    if !matches!(
        crate::txt(&session["status"]),
        "ready_check" | "banning" | "spawning" | "active"
    ) {
        return None;
    }
    let link = session["my_voice_link"].as_str()?;
    let (guild, channel) = link
        .strip_prefix("discord://discord.com/channels/")?
        .split_once('/')?;
    let valid =
        |id: &str| id.bytes().all(|b| b.is_ascii_digit()) && id.parse::<u64>().is_ok_and(|n| n > 0);
    (valid(guild) && valid(channel)).then_some(link)
}

pub fn open_voice(session: &Value) -> Result<(), &'static str> {
    let url = voice_link(session).ok_or("No team voice link available")?;
    open_url(url)
        .then_some(())
        .ok_or("Could not open Discord. Check the desktop app.")
}

struct Connection {
    stream: TcpStream,
    input: Vec<u8>,
    start: Instant,
}

pub struct SignIn {
    listener: TcpListener,
    connection: Option<Connection>,
    state: String,
    verifier: String,
    start: Instant,
}

impl SignIn {
    fn bind() -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            connection: None,
            state: random_value()?,
            verifier: random_value()?,
            start: Instant::now(),
        })
    }

    pub fn start(base: &str) -> Result<Self, String> {
        let flow = Self::bind().map_err(|_| "Could not start local Discord sign-in")?;
        let port = flow
            .listener
            .local_addr()
            .map_err(|_| "No local callback address")?
            .port();
        let url = format!(
            "{base}/api/auth/discord/login?client={port}&state={}&challenge={}",
            flow.state,
            challenge(&flow.verifier)
        );
        if !open_url(&url) {
            return Err("Could not open your default browser".into());
        }
        Ok(flow)
    }

    // The server emits only URL-safe base64 tokens. Ignore other requests,
    // including unknown states, without consuming the pending sign-in.
    fn parse(&self, line: &str) -> Option<Result<String, String>> {
        let mut words = line.split_ascii_whitespace();
        if words.next()? != "GET" {
            return None;
        }
        let query = words.next()?.strip_prefix("/callback?")?;
        let mut state = None;
        let mut code = None;
        let mut error = None;
        for param in query.split('&') {
            let (key, value) = param.split_once('=')?;
            match key {
                "state" if state.is_none() => state = Some(value),
                "code" if code.is_none() => code = Some(value),
                "error" if error.is_none() => error = Some(value),
                "provider" => {}
                _ => return None,
            }
        }
        if state? != self.state {
            return None;
        }
        if let Some(reason) = error {
            return Some(Err(match reason {
                "access_denied" => "Discord sign-in cancelled",
                "banned" => "This QWLeague account is suspended",
                _ => "Discord sign-in failed. Try again with F2.",
            }
            .into()));
        }
        let code = code?;
        if code.len() != 43
            || !code
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return None;
        }
        Some(Ok(code.to_owned()))
    }

    pub fn poll(&mut self) -> Option<Result<(String, String), String>> {
        if self.start.elapsed() >= Duration::from_secs(600) {
            return Some(Err("Discord sign-in timed out. Try F2 again.".into()));
        }
        if self.connection.is_none() {
            let (stream, _) = match self.listener.accept() {
                Ok(pair) => pair,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return None,
                Err(_) => return Some(Err("Could not receive Discord sign-in".into())),
            };
            stream.set_nonblocking(true).ok()?;
            self.connection = Some(Connection {
                stream,
                input: vec![],
                start: Instant::now(),
            });
        }
        let mut conn = self.connection.take()?;
        if conn.start.elapsed() > Duration::from_secs(2) {
            return None;
        }
        let mut buf = [0; 2048];
        match conn.stream.read(&mut buf) {
            Ok(0) => return None,
            Ok(n) => conn.input.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(_) => return None,
        }
        if conn.input.len() > 8192 {
            return None;
        }
        if !conn.input.windows(4).any(|s| s == b"\r\n\r\n") {
            self.connection = Some(conn);
            return None;
        }
        let first = conn.input.split(|b| *b == b'\n').next()?;
        let result = self.parse(std::str::from_utf8(first).ok()?);
        let (status, text) = match &result {
            Some(Ok(_)) => (
                "200 OK",
                "Return to QWL Commander to check sign-in. You can close this tab.",
            ),
            Some(Err(_)) => (
                "200 OK",
                "Sign-in was not completed. Return to QWL Commander.",
            ),
            None => (
                "400 Bad Request",
                "Invalid callback. Return to QWL Commander.",
            ),
        };
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{text}",
            text.len()
        );
        let _ = conn.stream.write_all(response.as_bytes());
        result.map(|r| r.map(|code| (code, std::mem::take(&mut self.verifier))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn voice_requires_a_live_team_channel() {
        let link = "discord://discord.com/channels/12345/67890";
        let mut s = serde_json::json!({"status":"active","my_voice_link":link});
        for state in ["ready_check", "banning", "spawning", "active"] {
            s["status"] = state.into();
            assert_eq!(voice_link(&s), Some(link));
        }
        for state in ["finished", "aborted", ""] {
            s["status"] = state.into();
            assert_eq!(voice_link(&s), None);
        }
        s["status"] = "active".into();
        for bad in [
            "",
            "file:///example",
            "discord://other/channels/123/456",
            "discord://discord.com/channels/1/2/3",
            "discord://discord.com/channels/1/2?x",
            "discord://discord.com/channels/0/1",
        ] {
            s["my_voice_link"] = bad.into();
            assert_eq!(voice_link(&s), None);
        }
    }
    #[test]
    fn pkce_matches_server_example() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }
    #[test]
    fn only_own_callback_completes() {
        let flow = SignIn::bind().unwrap();
        let code = random_value().unwrap();
        let state = &flow.state;
        assert!(
            flow.parse(&format!("GET /callback?code={code}&state=wrong HTTP/1.1"))
                .is_none()
        );
        assert!(
            flow.parse(&format!(
                "GET /callback?code={code}&state={state}&state=other HTTP/1.1"
            ))
            .is_none()
        );
        assert!(
            flow.parse(&format!(
                "GET /callback?state={state}&error=access_denied HTTP/1.1"
            ))
            .unwrap()
            .is_err()
        );
        assert_eq!(
            flow.parse(&format!("GET /callback?code={code}&state={state} HTTP/1.1")),
            Some(Ok(code))
        );
    }
}
