//! Turning a validated pass-2 reply into the rows of one system's subtree, keeping ids, and the
//! parts that stay on a remap, as they were.

use std::collections::{HashMap, HashSet};

use graph::{
    Candidate, Component, ComponentId, Description, FileRow, PlacedFile, Previous, UnixSeconds,
    assign_ids, member_hash,
};

use super::parts::{PartPlan, SystemMap};

/// One system as stored before pass 2, with the files its patterns give it.
#[derive(Debug, Clone)]
pub struct SystemBefore<'a> {
    pub system: &'a Component,
    /// Everything below the system, at any depth.
    pub subtree: Vec<&'a Component>,
    /// The system's files, in path order.
    pub files: Vec<&'a FileRow>,
}

impl SystemBefore<'_> {
    /// Parts directly under the system that are not stale: a remap leaves them alone.
    pub fn kept_parts(&self) -> Vec<&Component> {
        self.subtree
            .iter()
            .filter(|part| part.parent == Some(self.system.id) && !part.stale)
            .copied()
            .collect()
    }

    /// Ids of the kept parts and of everything below them.
    pub fn kept_ids(&self) -> HashSet<ComponentId> {
        let mut kept: HashSet<ComponentId> = self.kept_parts().iter().map(|part| part.id).collect();
        let mut grew = true;
        while grew {
            let before = kept.len();
            for part in &self.subtree {
                if part.parent.is_some_and(|parent| kept.contains(&parent)) {
                    kept.insert(part.id);
                }
            }
            grew = kept.len() > before;
        }
        kept
    }

    /// Files pass 2 maps again: all of them, less those sitting in `kept` parts.
    pub fn files_to_map(&self, kept: &HashSet<ComponentId>) -> Vec<&FileRow> {
        self.files
            .iter()
            .filter(|file| !file.component.is_some_and(|id| kept.contains(&id)))
            .copied()
            .collect()
    }
}

/// The rows a save writes for one system.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Subtree {
    pub components: Vec<Component>,
    pub files: Vec<PlacedFile>,
    pub descriptions: Vec<Description>,
}

/// The system holding all its files as one stale leaf: where a first map starts, so the map
/// shows something until pass 2 succeeds.
pub fn placeholder(
    system: Component,
    files: &[&FileRow],
    description: Option<Description>,
) -> Subtree {
    let component = Component {
        member_hash: member_hash(files.iter().copied()),
        stale: true,
        ..system
    };
    Subtree {
        files: placed(files, component.id),
        descriptions: description
            .map(|description| Description {
                component: component.id,
                component_hash: component.member_hash,
                ..description
            })
            .into_iter()
            .collect(),
        components: vec![component],
    }
}

/// The system's new subtree: the reply's parts with ids carried over by file overlap, next to
/// the `kept` parts and everything below them, which stay as they are. `reserved` holds every id
/// outside the system.
pub fn build_subtree(
    before: &SystemBefore,
    map: &SystemMap,
    kept: &HashSet<ComponentId>,
    reserved: &HashSet<ComponentId>,
    now: UnixSeconds,
) -> Subtree {
    let rows: HashMap<&str, &FileRow> = before
        .files
        .iter()
        .map(|file| (file.path.as_str(), *file))
        .collect();
    let mut drafts = Vec::new();
    flatten(&map.parts, None, 1, &mut drafts);

    let previous = Previous {
        components: before.subtree.iter().map(|part| (*part).clone()).collect(),
        file_components: before
            .files
            .iter()
            .filter_map(|file| Some((file.path.clone(), file.component?)))
            .collect(),
    };
    let mut taken = reserved.clone();
    taken.extend(kept.iter().copied());
    taken.insert(before.system.id);
    let candidates: Vec<Candidate> = drafts
        .iter()
        .map(|draft| Candidate {
            level: draft.level,
            paths: draft.files.clone(),
        })
        .collect();
    let ids = assign_ids(&candidates, &previous, &taken);

    let system = Component {
        member_hash: member_hash(before.files.iter().copied()),
        stale: false,
        ..before.system.clone()
    };
    let mut subtree = Subtree {
        descriptions: vec![description(
            &system,
            &system.name,
            &map.description,
            &map.tags,
            now,
        )],
        components: vec![system.clone()],
        files: Vec::new(),
    };
    for (index, draft) in drafts.iter().enumerate() {
        let members: Vec<&FileRow> = draft.files.iter().map(|path| rows[path]).collect();
        let component = Component {
            id: ids[index],
            parent: Some(draft.parent.map_or(system.id, |parent| ids[parent])),
            level: draft.level,
            name: draft.part.name.clone(),
            member_hash: member_hash(members.iter().copied()),
            stale: false,
        };
        let part = draft.part;
        subtree.descriptions.push(description(
            &component,
            &part.name,
            &part.description,
            &part.tags,
            now,
        ));
        if part.parts.is_empty() {
            subtree.files.extend(placed(&members, component.id));
        }
        subtree.components.push(component);
    }
    for part in before.subtree.iter().filter(|part| kept.contains(&part.id)) {
        subtree.components.push((*part).clone());
    }
    for file in before.files.iter() {
        if let Some(component) = file.component.filter(|id| kept.contains(id)) {
            subtree.files.extend(placed(&[file], component));
        }
    }
    subtree
}

/// A part with the paths of every file in its subtree, parents before children.
struct Draft<'a> {
    part: &'a PartPlan,
    parent: Option<usize>,
    level: u32,
    files: Vec<&'a str>,
}

fn flatten<'a>(
    parts: &'a [PartPlan],
    parent: Option<usize>,
    level: u32,
    drafts: &mut Vec<Draft<'a>>,
) {
    for part in parts {
        let index = drafts.len();
        let mut files: Vec<&str> = part.files.iter().map(String::as_str).collect();
        files.extend(
            part.parts
                .iter()
                .flat_map(|child| child.files.iter().map(String::as_str)),
        );
        files.sort_unstable();
        drafts.push(Draft {
            part,
            parent,
            level,
            files,
        });
        flatten(&part.parts, Some(index), level + 1, drafts);
    }
}

fn placed(files: &[&FileRow], component: ComponentId) -> Vec<PlacedFile> {
    files
        .iter()
        .map(|file| PlacedFile {
            path: file.path.clone(),
            component,
            content_hash: file.content_hash,
        })
        .collect()
}

fn description(
    component: &Component,
    name: &str,
    summary: &str,
    tags: &[String],
    now: UnixSeconds,
) -> Description {
    Description {
        component: component.id,
        component_hash: component.member_hash,
        name: name.to_string(),
        summary: summary.to_string(),
        tags: tags.to_vec(),
        written_at: now,
    }
}
