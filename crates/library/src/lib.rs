//! Local folders, atomic file operations and draft recovery.

pub mod bridge;
pub mod catalog;
mod recovery;

use std::fs::{self, File, Metadata};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

pub use catalog::{CachedLibrary, CallableProgramInfo, LibraryCatalog, OpenDocumentOverlay};
pub use recovery::{
    AppData, BridgeInfo, CalculatorHistoryEntry, CalculatorHistoryRow, CalculatorSessionState,
    CalculatorVariable, Draft, DraftOrigin, DraftWriter, MAX_CALCULATOR_HISTORY, NumberDisplay,
    NumberNotation, Recovery, Session,
};

pub const MAX_DOCUMENT: usize = 64 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Ungültiger Pfad: {}", .0.display())]
    Path(PathBuf),
    #[error("Die Datei wurde außerhalb von TI-ReSpire geändert oder das Ziel ist belegt: {}", .0.display())]
    Conflict(PathBuf),
    #[error("Die Datei überschreitet das Größenlimit")]
    Limit,
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Watch(#[from] notify::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

impl Error {
    pub fn is_missing(&self) -> bool {
        matches!(self, Self::Io(error) if error.kind() == io::ErrorKind::NotFound)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expected {
    Missing,
    Content([u8; 32]),
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub folder: bool,
    pub modified: Option<SystemTime>,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct Library {
    root: PathBuf,
}

impl Library {
    pub fn open(path: &Path) -> Result<Self> {
        let root = path.canonicalize()?;
        if !root.is_dir() {
            return Err(Error::Path(root));
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn directory(&self, path: &Path) -> Result<PathBuf> {
        let directory = path.canonicalize()?;
        if !directory.starts_with(&self.root) || !directory.is_dir() {
            return Err(Error::Path(directory));
        }
        Ok(directory)
    }

    pub fn list(&self, path: &Path) -> Result<Vec<Entry>> {
        let directory = self.directory(path)?;
        let mut entries = Vec::new();
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let ty = match entry.file_type() {
                Ok(ty) => ty,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            let path = entry.path();
            if ty.is_dir() || ty.is_file() && is_tns(&path) {
                let info = match entry.metadata() {
                    Ok(info) => info,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(error.into()),
                };
                entries.push(Entry {
                    name: entry.file_name().to_string_lossy().into_owned(),
                    path,
                    folder: ty.is_dir(),
                    modified: info.modified().ok(),
                    size: info.len(),
                });
            }
        }
        entries.sort_by_cached_key(|entry| (!entry.folder, entry.name.to_lowercase()));
        Ok(entries)
    }

    pub fn new_folder(&self, parent: &Path, name: &str) -> Result<PathBuf> {
        let destination = self.directory(parent)?.join(component(name)?);
        if let Err(error) = fs::create_dir(&destination) {
            return Err(file_error(error, &destination));
        }
        Ok(destination)
    }

    pub fn import(&self, from: &Path, to: &Path) -> Result<PathBuf> {
        if !is_tns(from) {
            return Err(Error::Path(from.to_path_buf()));
        }
        let name = from
            .file_name()
            .ok_or_else(|| Error::Path(from.to_path_buf()))?;
        let path = self.directory(to)?.join(name);
        let source = read(from)?;
        save(&path, &source, Expected::Missing)?;
        Ok(path)
    }

    pub fn move_entry(&self, from: &Path, directory: &Path, name: &str) -> Result<PathBuf> {
        let source_parent =
            self.directory(from.parent().ok_or_else(|| Error::Path(from.into()))?)?;
        let source_name = from.file_name().ok_or_else(|| Error::Path(from.into()))?;
        let from = source_parent.join(source_name);
        let properties = fs::symlink_metadata(&from)?;
        if properties.file_type().is_symlink() || (!properties.is_dir() && !is_tns(&from)) {
            return Err(Error::Path(from));
        }
        let destination = self.directory(directory)?.join(component(name)?);
        if from == destination {
            return Ok(from);
        }
        if properties.is_dir() {
            ensure_missing(&destination)?;
            fs::rename(&from, &destination).map_err(|error| file_error(error, &destination))?;
        } else {
            if !is_tns(&destination) {
                return Err(Error::Path(destination));
            }
            // Creating a hard link reserves an unused name atomically. Use a
            // verified copy when the folders are on different filesystems.
            if let Err(error) = fs::hard_link(&from, &destination) {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    return Err(Error::Conflict(destination));
                }
                let bytes = read(&from)?;
                save(&destination, &bytes, Expected::Missing)?;
                ensure_current(&from, Expected::Content(fingerprint(&bytes)))?;
            }
            fs::remove_file(&from)?;
        }
        Ok(destination)
    }
}

pub fn watch(path: &Path, changed: impl Fn() + Send + 'static) -> Result<RecommendedWatcher> {
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if event.is_err() || event.is_ok_and(|event| !matches!(event.kind, EventKind::Access(_))) {
            changed();
        }
    })?;
    watcher.watch(path, RecursiveMode::NonRecursive)?;
    Ok(watcher)
}

pub fn is_tns(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("tns"))
}

pub fn component(name: &str) -> Result<&str> {
    let path = Path::new(name);
    let valid = matches!(
        path.components().collect::<Vec<_>>().as_slice(),
        [Component::Normal(_)]
    ) && !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '?' | '*' | '"' | '<' | '>' | '|')
        });
    if valid {
        let base = name.split('.').next().unwrap_or("").to_ascii_uppercase();
        let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&base.as_str())
            || ["COM", "LPT"].iter().any(|prefix| {
                base.strip_prefix(prefix).is_some_and(|suffix| {
                    suffix.len() == 1 && suffix.as_bytes()[0].is_ascii_digit()
                })
            });
        if !reserved {
            return Ok(name);
        }
    }
    Err(Error::Path(path.to_path_buf()))
}

pub fn read(path: &Path) -> Result<Vec<u8>> {
    let file = File::open(path)?;
    if file.metadata()?.len() > MAX_DOCUMENT as u64 {
        return Err(Error::Limit);
    }
    let mut bytes = Vec::new();
    file.take((MAX_DOCUMENT + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_DOCUMENT {
        return Err(Error::Limit);
    }
    Ok(bytes)
}

pub fn fingerprint(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

fn ensure_missing(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(Error::Conflict(path.into())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn current_properties(path: &Path) -> Result<Metadata> {
    let props = fs::symlink_metadata(path)?;
    if !props.is_file() {
        return Err(Error::Path(path.into()));
    }
    Ok(props)
}

fn ensure_current(path: &Path, expected: Expected) -> Result<()> {
    match expected {
        Expected::Missing => ensure_missing(path),
        Expected::Content(expected) => {
            if let Err(error) = current_properties(path) {
                return Err(if error.is_missing() {
                    Error::Conflict(path.into())
                } else {
                    error
                });
            }
            let file = File::open(path)?;
            let mut hash = Sha256::new();
            if io::copy(&mut file.take((MAX_DOCUMENT + 1) as u64), &mut hash)? > MAX_DOCUMENT as u64
                || <[u8; 32]>::from(hash.finalize()) != expected
            {
                return Err(Error::Conflict(path.into()));
            }
            Ok(())
        }
    }
}

pub fn save(path: &Path, bytes: &[u8], expected: Expected) -> Result<()> {
    if bytes.len() > MAX_DOCUMENT {
        return Err(Error::Limit);
    }
    atomic_write(path, bytes, Some(expected))
}

fn atomic_write(path: &Path, bytes: &[u8], expected: Option<Expected>) -> Result<()> {
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    if let Some(expected) = expected {
        ensure_current(path, expected)?;
    }
    if expected == Some(Expected::Missing) {
        file.persist_noclobber(path)
            .map_err(|error| file_error(error.error, path))?;
    } else {
        file.persist(path)
            .map_err(|error| file_error(error.error, path))?;
    }
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(())
}

fn file_error(error: io::Error, path: &Path) -> Error {
    if error.kind() == io::ErrorKind::AlreadyExists {
        Error::Conflict(path.into())
    } else {
        error.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_saves_detect_external_changes() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("formeln.tns");
        save(&path, b"old", Expected::Missing).unwrap();
        fs::write(&path, b"external").unwrap();
        assert!(matches!(
            save(&path, b"new", Expected::Content(fingerprint(b"old"))),
            Err(Error::Conflict(_))
        ));
        assert_eq!(fs::read(&path).unwrap(), b"external");
        save(&path, b"new", Expected::Content(fingerprint(b"external"))).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }

    #[test]
    fn ordinary_folders_and_moves_preserve_both_versions_on_conflict() {
        let root = tempfile::tempdir().unwrap();
        let library = Library::open(root.path()).unwrap();
        let to = library.new_folder(library.root(), "Sammlung").unwrap();
        let source = library.root().join("formeln.tns");
        fs::write(&source, b"source").unwrap();
        fs::write(to.join("formeln.tns"), b"destination").unwrap();
        assert!(matches!(
            library.move_entry(&source, &to, "formeln.tns"),
            Err(Error::Conflict(_))
        ));
        let destination = library.move_entry(&source, &to, "formeln2.tns").unwrap();
        assert_eq!(fs::read(destination).unwrap(), b"source");
        assert!(!source.exists());
        assert_eq!(library.list(&to).unwrap().len(), 2);
    }
}
