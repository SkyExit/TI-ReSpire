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
