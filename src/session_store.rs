//! One saved login per API origin. Only the two session cookies are persisted.
use std::io;

pub struct Store(String);

impl Store {
    pub fn new(base: &str) -> Self {
        // Only the fixed production, dev and loopback origins from main are accepted.
        Self(base.replace([':', '/'], "_"))
    }
    pub fn load(&self) -> io::Result<Option<(String, String)>> {
        let Some(data) = platform::read(&self.0)? else {
            return Ok(None);
        };
        let (session, csrf): (String, String) = serde_json::from_slice(&data)?;
        let valid = |s: &str| {
            !s.is_empty()
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        };
        if !valid(&session) || !valid(&csrf) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Some((session, csrf)))
    }
    pub fn save(&self, session: &str, csrf: &str) -> io::Result<()> {
        platform::write(&self.0, serde_json::to_vec(&(session, csrf))?)
    }
    pub fn remove(&self) -> io::Result<()> {
        platform::remove(&self.0)
    }
}

#[cfg(windows)]
mod platform {
    use std::{io, ptr};
    use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
    use windows_sys::Win32::Security::Credentials::*;

    fn target(key: &str) -> Vec<u16> {
        format!("QWLeague/terminal/{key}")
            .encode_utf16()
            .chain([0])
            .collect()
    }
    fn missing() -> io::Result<()> {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
            Ok(())
        } else {
            Err(error)
        }
    }
    pub fn read(key: &str) -> io::Result<Option<Vec<u8>>> {
        let name = target(key);
        let mut entry = ptr::null_mut();
        // SAFETY: name is NUL terminated. Copy the blob while the credential
        // returned by CredReadW is live and free the allocation exactly once.
        unsafe {
            if CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut entry) == 0 {
                missing()?;
                return Ok(None);
            }
            let value = &*entry;
            let data = if value.CredentialBlobSize == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(value.CredentialBlob, value.CredentialBlobSize as usize)
                    .to_vec()
            };
            CredFree(entry.cast());
            Ok(Some(data))
        }
    }
    pub fn write(key: &str, mut data: Vec<u8>) -> io::Result<()> {
        let mut name = target(key);
        let entry = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: name.as_mut_ptr(),
            CredentialBlob: data.as_mut_ptr(),
            CredentialBlobSize: data.len() as u32,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // SAFETY: both owned buffers remain valid for the synchronous call.
        if unsafe { CredWriteW(&entry, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    pub fn remove(key: &str) -> io::Result<()> {
        let name = target(key);
        // SAFETY: name is a live NUL-terminated UTF-16 buffer.
        if unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            missing()?;
        }
        Ok(())
    }
}

#[cfg(unix)]
mod platform {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    use std::{env, fs, io, io::Write, path::PathBuf};

    fn path(key: &str) -> io::Result<PathBuf> {
        let root = env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
            .filter(|p| p.is_absolute())
            .ok_or(io::ErrorKind::NotFound)?;
        let dir = root.join("qwleague-terminal");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)?;
        let meta = dir.symlink_metadata()?;
        if !meta.is_dir() || meta.permissions().mode() & 0o077 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(dir.join(key))
    }
    pub fn read(key: &str) -> io::Result<Option<Vec<u8>>> {
        let file = path(key)?;
        match file.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
            Ok(meta) if !meta.is_file() || meta.permissions().mode() & 0o077 != 0 => {
                Err(io::ErrorKind::PermissionDenied.into())
            }
            Ok(_) => fs::read(file).map(Some),
        }
    }
    pub fn write(key: &str, data: Vec<u8>) -> io::Result<()> {
        let file = path(key)?;
        let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
        let mut out = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        let result = out.write_all(&data).and_then(|_| fs::rename(&tmp, file));
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
    pub fn remove(key: &str) -> io::Result<()> {
        match fs::remove_file(path(key)?) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_origins_and_explicit_removal() {
        let key = format!("test-{}", std::process::id());
        let store = Store::new(&key);
        let other = Store::new(&format!("{key}-other"));
        store.save("test_session", "test-csrf").unwrap();
        assert_eq!(
            store.load().unwrap(),
            Some(("test_session".into(), "test-csrf".into()))
        );
        assert!(other.load().unwrap().is_none());
        store.save("new", "csrf").unwrap();
        assert_eq!(store.load().unwrap(), Some(("new".into(), "csrf".into())));
        store.remove().unwrap();
        assert!(store.load().unwrap().is_none());
        store.remove().unwrap();
    }
}
