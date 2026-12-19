use std::io::{self, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::{DevicePath, Error, Result, Session};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expected {
    Missing,
    Content([u8; 32]),
}

pub fn digest(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

struct HashWriter(Sha256);

impl Write for HashWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.update(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) trait Remote {
    fn exists(&mut self, path: &DevicePath) -> Result<bool>;
    fn read(&mut self, path: &DevicePath) -> Result<Vec<u8>>;
    fn hash(&mut self, path: &DevicePath) -> Result<[u8; 32]>;
    fn write(&mut self, path: &DevicePath, bytes: &[u8]) -> Result<()>;
    fn mv(&mut self, from: &DevicePath, to: &DevicePath) -> Result<()>;
    fn rm(&mut self, path: &DevicePath) -> Result<()>;
}

impl Remote for Session {
    fn exists(&mut self, path: &DevicePath) -> Result<bool> {
        match self.stat(path) {
            Ok(_) => Ok(true),
            Err(Error::Missing(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn read(&mut self, path: &DevicePath) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        self.download_file(path, &mut data)?;
        Ok(data)
    }

    fn hash(&mut self, path: &DevicePath) -> Result<[u8; 32]> {
        let mut writer = HashWriter(Sha256::new());
        self.download_file(path, &mut writer)?;
        Ok(writer.0.finalize().into())
    }

    fn write(&mut self, path: &DevicePath, bytes: &[u8]) -> Result<()> {
        self.write_file(path, bytes)
    }

    fn mv(&mut self, from: &DevicePath, to: &DevicePath) -> Result<()> {
        self.rename(from, to)
    }

    fn rm(&mut self, path: &DevicePath) -> Result<()> {
        self.remove_file(path)
    }
}

fn current(remote: &mut impl Remote, path: &DevicePath, expected: Expected) -> Result<()> {
    match expected {
        Expected::Missing if !remote.exists(path)? => Ok(()),
        Expected::Content(expected) if remote.exists(path)? && remote.hash(path)? == expected => {
            Ok(())
        }
        _ => Err(Error::Conflict(path.clone())),
    }
}

static TEMP_NUMBER: AtomicU64 = AtomicU64::new(0);

fn temp_path(remote: &mut impl Remote, base: &DevicePath) -> Result<DevicePath> {
    let ticks = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let parent = base.parent();
    for _ in 0..16 {
        let counter = TEMP_NUMBER.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(&format!(
            "rs{:012x}.tns",
            ticks.wrapping_add(counter) & 0xffff_ffff_ffff
        ))?;
        if !remote.exists(&path)? {
            return Ok(path);
        }
    }
    Err(Error::Conflict(base.clone()))
}

fn recovery(path: &DevicePath, recover: &DevicePath, error: Error) -> Error {
    Error::Recovery {
        path: path.clone(),
        recovery: recover.clone(),
        cause: Box::new(error),
    }
}

pub(super) fn upload(
    remote: &mut impl Remote,
    path: &DevicePath,
    expected: Expected,
    data: &[u8],
    backup: impl FnOnce(&[u8]) -> io::Result<()>,
) -> Result<bool> {
    let target_hash = digest(data);
    match expected {
        Expected::Content(hash) => {
            let previous = remote.read(path)?;
            if digest(&previous) != hash {
                return Err(Error::Conflict(path.clone()));
            }
            if hash == target_hash {
                return Ok(false);
            }
            backup(&previous)?;
        }
        Expected::Missing => current(remote, path, expected)?,
    }
    let stage = temp_path(remote, path)?;
    remote
        .write(&stage, data)
        .map_err(|error| recovery(path, &stage, error))?;
    if remote
        .hash(&stage)
        .map_err(|error| recovery(path, &stage, error))?
        != target_hash
    {
        return Err(recovery(path, &stage, Error::Verify));
    }
    if let Err(error) = current(remote, path, expected) {
        return match remote.rm(&stage) {
            Ok(()) => Err(error),
            Err(failure) => Err(recovery(path, &stage, failure)),
        };
    }

    let previous = if matches!(expected, Expected::Content(_)) {
        let old = temp_path(remote, path).map_err(|error| recovery(path, &stage, error))?;
        remote
            .mv(path, &old)
            .map_err(|error| recovery(path, &old, error))?;
        Some(old)
    } else {
        None
    };
    if let Err(error) = remote.mv(&stage, path) {
        if let Some(old) = &previous {
            if matches!(remote.exists(path), Ok(false)) && remote.mv(old, path).is_ok() {
                return Err(recovery(path, &stage, error));
            }
            return Err(recovery(path, old, error));
        }
        return Err(recovery(path, &stage, error));
    }
    let recovery_path = previous.as_ref().unwrap_or(&stage);
    if remote
        .hash(path)
        .map_err(|error| recovery(path, recovery_path, error))?
        != target_hash
    {
        return Err(recovery(path, recovery_path, Error::Verify));
    }
    if let Some(old) = previous {
        remote
            .rm(&old)
            .map_err(|error| recovery(path, &old, error))?;
        return Ok(true);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Storage {
        files: HashMap<DevicePath, Vec<u8>>,
        fail_second_move: bool,
        moves: usize,
    }

    impl Remote for Storage {
        fn exists(&mut self, path: &DevicePath) -> Result<bool> {
            Ok(self.files.contains_key(path))
        }
        fn read(&mut self, path: &DevicePath) -> Result<Vec<u8>> {
            self.files
                .get(path)
                .cloned()
                .ok_or_else(|| Error::Missing(path.clone()))
        }
        fn hash(&mut self, path: &DevicePath) -> Result<[u8; 32]> {
            Ok(digest(&self.read(path)?))
        }
        fn write(&mut self, path: &DevicePath, bytes: &[u8]) -> Result<()> {
            self.files.insert(path.clone(), bytes.to_vec());
            Ok(())
        }
        fn mv(&mut self, from: &DevicePath, to: &DevicePath) -> Result<()> {
            self.moves += 1;
            if self.fail_second_move && self.moves == 2 {
                return Err(Error::Timeout);
            }
            if self.files.contains_key(to) {
                return Err(Error::Conflict(to.clone()));
            }
            let bytes = self
                .files
                .remove(from)
                .ok_or_else(|| Error::Missing(from.clone()))?;
            self.files.insert(to.clone(), bytes);
            Ok(())
        }
        fn rm(&mut self, path: &DevicePath) -> Result<()> {
            self.files.remove(path);
            Ok(())
        }
    }

    #[test]
    fn upload_verifies_and_backs_up_versions() {
        let mut storage = Storage::default();
        let file = DevicePath::library().join("formeln.tns").unwrap();
        upload(
            &mut storage,
            &file,
            Expected::Missing,
            b"first",
            |_| unreachable!(),
        )
        .unwrap();
        let mut backup = Vec::new();
        upload(
            &mut storage,
            &file,
            Expected::Content(digest(b"first")),
            b"second",
            |previous| {
                backup.extend_from_slice(previous);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(backup, b"first");
        assert_eq!(
            storage.files,
            HashMap::from([(file.clone(), b"second".to_vec())])
        );
        assert!(matches!(
            upload(
                &mut storage,
                &file,
                Expected::Content(digest(b"first")),
                b"third",
                |_| unreachable!()
            ),
            Err(Error::Conflict(_))
        ));
    }

    #[test]
    fn interrupted_replacement_restores_target_and_keeps_staging() {
        let file = DevicePath::library().join("formeln.tns").unwrap();
        let mut storage = Storage {
            files: HashMap::from([(file.clone(), b"old".to_vec())]),
            fail_second_move: true,
            moves: 0,
        };
        let error = upload(
            &mut storage,
            &file,
            Expected::Content(digest(b"old")),
            b"new",
            |_| Ok(()),
        )
        .unwrap_err();
        let Error::Recovery { recovery, .. } = error else {
            panic!("{error}");
        };
        assert_eq!(storage.files[&file], b"old");
        assert_eq!(storage.files[&recovery], b"new");
    }
}
