//! Play a local alert alongside the executable. No network or audio downloads.
use std::path::Path;

#[derive(Debug, PartialEq)]
pub enum Cue {
    Play,
    Stop,
}

const ORGAN: &[u8] = include_bytes!("../assets/ready.mp3");

// Both MCI and the Linux players need a path. Close the player before
// removing its temporary file, including on early exits during playback.
pub struct Playback {
    player: Player,
    _clip: Option<Clip>,
}
#[derive(Debug, PartialEq)]
// MCI gives no result after playback has started.
#[cfg_attr(windows, allow(dead_code))]
pub enum Outcome {
    Playing,
    Done,
    Failed,
}
impl Playback {
    pub fn outcome(&mut self) -> Outcome {
        self.player.outcome()
    }
}
struct Clip(std::path::PathBuf);
impl Clip {
    fn create() -> Option<Self> {
        use std::io::Write;
        let mut bytes = [0u8; 16];
        aws_lc_rs::rand::fill(&mut bytes).ok()?;
        let path =
            std::env::temp_dir().join(format!("qwl-{:032x}.mp3", u128::from_le_bytes(bytes)));
        let mut file = std::fs::File::create_new(&path).ok()?;
        let clip = Self(path);
        let result = file.write_all(ORGAN);
        drop(file);
        result.ok()?;
        Some(clip)
    }
}
impl Drop for Clip {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub fn play() -> Option<Playback> {
    let path = std::env::current_exe().ok()?.with_file_name("ready.mp3");
    let clip = if path.is_file() {
        None
    } else {
        Some(Clip::create()?)
    };
    let player = Player::start(clip.as_ref().map_or(&path, |c| &c.0))?;
    Some(Playback {
        player,
        _clip: clip,
    })
}

#[test]
fn embedded_sound_has_a_temporary_lifetime() {
    let clip = Clip::create().unwrap();
    let path = clip.0.clone();
    assert_eq!(std::fs::read(&path).unwrap().as_slice(), ORGAN);
    drop(clip);
    assert!(!path.exists());
}

#[cfg(unix)]
#[test]
fn a_player_that_exits_with_an_error_is_noticed() {
    for (program, expected) in [("true", Outcome::Done), ("false", Outcome::Failed)] {
        let mut player = Player(std::process::Command::new(program).spawn().unwrap());
        let _ = player.0.wait();
        assert_eq!(player.outcome(), expected);
    }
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
    // MCI reports a failure to play right away in start.
    fn outcome(&mut self) -> Outcome {
        Outcome::Playing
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
    // A player can start and still fail, for example without an audio device.
    fn outcome(&mut self) -> Outcome {
        match self.0.try_wait() {
            Ok(None) => Outcome::Playing,
            Ok(Some(status)) if status.success() => Outcome::Done,
            _ => Outcome::Failed,
        }
    }
}

#[cfg(unix)]
impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
