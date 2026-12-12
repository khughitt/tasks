//! One fresh index listing per working tree for a decay custody recheck.

use std::collections::BTreeMap;

pub(super) struct Index<'a>(BTreeMap<&'a [u8], Vec<&'a [u8]>>);

pub(super) enum IndexRead<'a> {
    PerTask,
    Invalid,
    Batch(Index<'a>),
}

impl<'a> Index<'a> {
    pub(super) fn parse(bytes: &'a [u8]) -> Option<Self> {
        let mut entries: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for line in bytes.split(|b| *b == 0).filter(|line| !line.is_empty()) {
            let tab = line.iter().position(|b| *b == b'\t')?;
            entries.entry(&line[tab + 1..]).or_default().push(line);
        }
        Some(Self(entries))
    }

    pub(super) fn task_entries(&self, md: &str, files: &str) -> Vec<&'a [u8]> {
        let mut entries = Vec::new();
        for path in [md, files] {
            let prefix = format!("{path}/");
            entries.extend(self.0.get(path.as_bytes()).into_iter().flatten().copied());
            entries.extend(
                self.0
                    .range(prefix.as_bytes()..)
                    .take_while(|(path, _)| path.starts_with(prefix.as_bytes()))
                    .flat_map(|(_, lines)| lines.iter().copied()),
            );
        }
        entries
    }
}
