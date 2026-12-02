use std::time::SystemTime;

use chrono::{DateTime, Local};

#[derive(Debug, Clone)]
pub struct LocalEntry {
    pub entry: ti_library::Entry,
    pub size_label: String,
    pub date_label: String,
}

impl LocalEntry {
    pub fn from_entry(entry: ti_library::Entry) -> Self {
        let size_label = if entry.folder {
            "Ordner".into()
        } else {
            format_size(entry.size)
        };
        let date_label = entry.modified.map_or_else(|| "—".into(), format_date);
        Self {
            entry,
            size_label,
            date_label,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DeviceEntry {
    pub entry: ti_usb::Entry,
    pub size_label: String,
}

impl DeviceEntry {
    pub fn from_entry(entry: ti_usb::Entry) -> Self {
        let size_label = if entry.folder {
            "Ordner".into()
        } else {
            format_size(u64::from(entry.size))
        };
        Self { entry, size_label }
    }
}

pub fn format_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_date(time: SystemTime) -> String {
    DateTime::<Local>::from(time)
        .format("%d.%m.%Y %H:%M")
        .to_string()
}

#[derive(Debug, Clone)]
pub struct Listing<T> {
    entries: Vec<(String, T)>,
    matches: Option<Vec<usize>>,
}

impl<T> Default for Listing<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            matches: None,
        }
    }
}

impl<T> Listing<T> {
    pub fn new(entries: Vec<T>, name: impl Fn(&T) -> Option<String>) -> Self {
        Self {
            entries: entries
                .into_iter()
                .filter_map(|entry| Some((name(&entry)?, entry)))
                .collect(),
            matches: None,
        }
    }

    pub fn filter(&mut self, query: &str) {
        self.matches = (!query.is_empty()).then(|| {
            self.entries
                .iter()
                .enumerate()
                .filter_map(|(index, (name, _))| name.contains(query).then_some(index))
                .collect()
        });
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.matches.as_ref().map_or(self.entries.len(), Vec::len)
    }

    pub fn get(&self, index: usize) -> &T {
        let index = self
            .matches
            .as_ref()
            .map_or(index, |matches| matches[index]);
        &self.entries[index].1
    }
}
