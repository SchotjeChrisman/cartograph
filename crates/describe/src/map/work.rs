//! What a mapping run has to do, decided from the stored map alone.

use std::collections::{HashMap, HashSet};

use graph::{Component, ComponentId, Description, FileRow};
use serde::{Deserialize, Serialize};

use super::patterns::PatternIndex;

/// The meta key holding the pass-1 split, as JSON `[{"id": 3, "patterns": ["src/"]}]`.
pub const SYSTEMS_KEY: &str = "map.systems";

/// One system of the pass-1 split: its component id and the patterns that give it its files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemEntry {
    pub id: i64,
    pub patterns: Vec<String>,
}

impl SystemEntry {
    pub fn component(&self) -> ComponentId {
        ComponentId(self.id)
    }
}

/// The stored map as a run starts.
#[derive(Debug, Clone, Default)]
pub struct MapState {
    pub entries: Vec<SystemEntry>,
    /// Every stored component.
    pub components: Vec<Component>,
    pub system_descriptions: HashMap<ComponentId, Description>,
    /// The files that belong on the map, in path order.
    pub files: Vec<FileRow>,
}

/// The work a run has to do.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Work {
    /// The pass-1 split without systems whose component is gone; their files are uncovered again.
    pub entries: Vec<SystemEntry>,
    /// Files no system pattern covers: pass 1 has to place them.
    pub uncovered: Vec<String>,
    /// Systems pass 2 has to map, in entry order.
    pub systems: Vec<ComponentId>,
}

impl Work {
    pub fn is_empty(&self) -> bool {
        self.uncovered.is_empty() && self.systems.is_empty()
    }
}

/// Stale systems, systems with a missing or outdated description, systems whose patterns cover
/// files that sit in no component, and files no pattern covers.
pub fn select_work(state: &MapState) -> Work {
    let by_id: HashMap<ComponentId, &Component> = state
        .components
        .iter()
        .map(|component| (component.id, component))
        .collect();
    let entries: Vec<SystemEntry> = state
        .entries
        .iter()
        .filter(|entry| by_id.contains_key(&entry.component()))
        .cloned()
        .collect();
    let owners = owner_index(&entries);

    let mut uncovered = Vec::new();
    let mut with_unplaced = HashSet::new();
    for file in &state.files {
        match owners.matching(&file.path) {
            None => uncovered.push(file.path.clone()),
            Some(found) if file.component.is_none() => {
                with_unplaced.insert(found.owner);
            }
            Some(_) => {}
        }
    }
    let systems = entries
        .iter()
        .enumerate()
        .filter(|(index, entry)| {
            let system = by_id[&entry.component()];
            let description_current = state
                .system_descriptions
                .get(&system.id)
                .is_some_and(|description| !description.is_stale_for(system));
            system.stale || !description_current || with_unplaced.contains(index)
        })
        .map(|(_, entry)| entry.component())
        .collect();
    Work {
        entries,
        uncovered,
        systems,
    }
}

/// The patterns of `entries`, owned by entry index. Stored patterns were checked when pass 1
/// wrote them, so problems are not expected here.
pub fn owner_index(entries: &[SystemEntry]) -> PatternIndex {
    PatternIndex::build(
        entries
            .iter()
            .enumerate()
            .map(|(index, entry)| (index, &entry.patterns[..])),
    )
    .0
}

#[cfg(test)]
mod tests {
    use super::*;
    use graph::{ContentHash, FileStatus, FileTags};

    fn file(path: &str, component: Option<i64>) -> FileRow {
        FileRow {
            id: 0,
            path: path.to_string(),
            repo: String::new(),
            language: Some("rust".to_string()),
            content_hash: None,
            size_bytes: 0,
            mtime_ns: None,
            status: FileStatus::Parsed,
            tags: FileTags::default(),
            component: component.map(ComponentId),
        }
    }

    fn system(id: i64, stale: bool) -> Component {
        Component {
            id: ComponentId(id),
            parent: None,
            level: 0,
            name: format!("S{id}"),
            member_hash: ContentHash::of_bytes(b"members"),
            stale,
        }
    }

    fn current_description(id: i64) -> (ComponentId, Description) {
        let description = Description {
            component: ComponentId(id),
            component_hash: ContentHash::of_bytes(b"members"),
            name: format!("S{id}"),
            summary: "s".to_string(),
            tags: vec!["t".to_string()],
            written_at: 0,
        };
        (ComponentId(id), description)
    }

    fn entry(id: i64, pattern: &str) -> SystemEntry {
        SystemEntry {
            id,
            patterns: vec![pattern.to_string()],
        }
    }

    #[test]
    fn a_first_map_puts_every_file_through_pass_one() {
        let state = MapState {
            files: vec![file("a.rs", None), file("b/c.rs", None)],
            ..MapState::default()
        };
        let work = select_work(&state);
        assert_eq!(work.uncovered, ["a.rs", "b/c.rs"]);
        assert!(work.systems.is_empty());
    }

    #[test]
    fn only_stale_undescribed_or_unplaced_systems_are_remapped() {
        let state = MapState {
            entries: vec![
                entry(1, "fresh/"),
                entry(2, "stale/"),
                entry(3, "undescribed/"),
                entry(4, "unplaced/"),
                entry(5, "gone/"),
            ],
            components: vec![
                system(1, false),
                system(2, true),
                system(3, false),
                system(4, false),
            ],
            system_descriptions: HashMap::from([
                current_description(1),
                current_description(2),
                current_description(4),
            ]),
            files: vec![
                file("fresh/a.rs", Some(1)),
                file("gone/b.rs", Some(5)),
                file("new/c.rs", None),
                file("stale/d.rs", Some(2)),
                file("undescribed/e.rs", Some(3)),
                file("unplaced/f.rs", Some(4)),
                file("unplaced/g.rs", None),
            ],
        };

        let work = select_work(&state);

        assert_eq!(
            work.systems,
            [ComponentId(2), ComponentId(3), ComponentId(4)]
        );
        assert_eq!(work.uncovered, ["gone/b.rs", "new/c.rs"]);
        assert_eq!(
            work.entries.len(),
            4,
            "a system whose component is gone is dropped"
        );
    }

    #[test]
    fn a_fresh_map_has_nothing_to_do() {
        let state = MapState {
            entries: vec![entry(1, "src/")],
            components: vec![system(1, false)],
            system_descriptions: HashMap::from([current_description(1)]),
            files: vec![file("src/a.rs", Some(1))],
        };
        assert!(select_work(&state).is_empty());
    }
}
