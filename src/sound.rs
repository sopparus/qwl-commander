//! Play a local alert alongside the executable. No network or audio downloads.
use std::path::Path;

#[derive(Debug, PartialEq)]
pub enum Cue {
    Play,
    Stop,
}

pub fn play() -> Option<Player> {
    let path = std::env::current_exe().ok()?.with_file_name("ready.mp3");
    if !path.is_file() {
        return None;
    }
    Player::start(&path)
}

#[cfg(windows)]
pub struct Player;

#[cfg(windows)]
fn mci(command: &str) -> bool {
    use std::ptr::null_mut;
    use windows_sys::Win32::Media::Multimedia::mciSendStringW;
    let cmd: Vec<u16> = command.encode_utf16().chain([0]).collect();
    // SAFETY: NUL-terminated input is valid for this call. No output or callback.
    unsafe { mciSendStringW(cmd.as_ptr(), null_mut(), 0, null_mut()) == 0 }
}

#[cfg(windows)]
impl Player {
    fn start(path: &Path) -> Option<Self> {
        // MCI plays asynchronously unless "wait" is requested.
        if !mci(&format!(
            r#"open "{}" type mpegvideo alias qwlready"#,
            path.to_str()?
        )) {
            return None;
        }
        let player = Self;
        mci("play qwlready").then_some(player)
    }
}

#[cfg(windows)]
impl Drop for Player {
    fn drop(&mut self) {
        mci("close qwlready");
    }
}

#[cfg(unix)]
pub struct Player(std::process::Child);

#[cfg(unix)]
impl Player {
    fn start(path: &Path) -> Option<Self> {
        use std::process::{Command, Stdio};
        let players: &[(&str, &[&str])] = &[
            ("afplay", &[]),
            ("mpg123", &["-q"]),
            ("gst-play-1.0", &["--no-interactive", "--quiet"]),
            ("ffplay", &["-nodisp", "-autoexit", "-loglevel", "quiet"]),
            ("mpv", &["--no-config", "--no-video", "--really-quiet"]),
        ];
        players.iter().find_map(|(program, args)| {
            Command::new(program)
                .args(*args)
                .arg(path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok()
                .map(Self)
        })
    }
}

#[cfg(unix)]
impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
