use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
#[derive(Serialize, Deserialize)]
pub(super) struct Session {
    pub(super) username: String,
    pub(super) token: String,
    pub(super) expires: u64,
}

impl Session {
    pub(super) fn valid(&self) -> bool {
        self.expires != u64::MAX
            && self.expires > timestamp().unwrap_or(u64::MAX)
            && valid_name(&self.username)
            && valid_secret(&self.token, 1, 4096)
    }
}

pub(super) fn valid_secret(s: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
}

pub(super) fn timestamp() -> io::Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_secs())
        .map_err(io::Error::other)
}

pub(super) struct Store(pub(super) PathBuf);

impl Store {
    fn dir(&self) -> io::Result<File> {
        // Acquire the handle needed for the final sync before changing any file.
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&self.0)?;
        if dir.metadata()?.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::other("account directory is not private"));
        }
        Ok(dir)
    }

    pub(super) fn load(&self) -> io::Result<Option<Session>> {
        let load = || -> io::Result<Session> {
            self.dir()?;
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(self.0.join("session.json"))?;
            let meta = file.metadata()?;
            if !meta.is_file() || meta.mode() & 0o077 != 0 || meta.len() > 8192 {
                return Err(io::Error::other("invalid account record"));
            }
            serde_json::from_reader(file.take(8193)).map_err(io::Error::other)
        };
        match load() {
            Ok(session) => Ok(Some(session)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err),
        }
    }

    pub(super) fn save(&self, session: &Session) -> io::Result<()> {
        use std::os::unix::fs::DirBuilderExt;
        match fs::DirBuilder::new().mode(0o700).create(&self.0) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err),
        }
        let dir = self.dir()?;
        let staging = self.0.join("session.new");
        if let Err(err) = fs::remove_file(&staging)
            && err.kind() != io::ErrorKind::NotFound
        {
            return Err(err);
        }
        let result = (|| {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&staging)?;
            serde_json::to_writer(&mut file, session)?;
            file.sync_all()?;
            let record = self.0.join("session.json");
            fs::rename(&staging, &record)?;
            if let Err(err) = dir.sync_all() {
                // The caller will revoke a failed sign-in. Don't restore it offline.
                fs::remove_file(record)?;
                let _ = dir.sync_all();
                return Err(err);
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(staging);
        }
        result
    }

    pub(super) fn remove(&self) -> io::Result<()> {
        match self.dir().and_then(|dir| {
            fs::remove_file(self.0.join("session.json"))?;
            dir.sync_all()
        }) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}
