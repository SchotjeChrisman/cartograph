//! Detecting that stored components no longer match the files, without reclustering.

use std::collections::{HashMap, HashSet};

use crate::components::ComponentId;
use crate::files::FileRow;
use crate::id::ContentHash;
use crate::identity::Previous;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Staleness {
    /// Components whose current member hash differs from the stored one.
    pub stale: HashSet<ComponentId>,
    /// Files that should be in a component but are in none, such as files added since.
    pub unassigned_files: usize,
}

/// Compares each stored component's hash with the hash of the files now assigned to it.
/// `is_member` says which files belong in components at all.
pub fn check_staleness(
    files: &[FileRow],
    previous: &Previous,
    is_member: impl Fn(&FileRow) -> bool,
) -> Staleness {
    let chains = previous.chains();
    let mut members: HashMap<ComponentId, Vec<&FileRow>> = HashMap::new();
    let mut unassigned_files = 0;
    for file in files.iter().filter(|file| is_member(file)) {
        match chains.get(file.path.as_str()) {
            Some(chain) => {
                for id in chain {
                    members.entry(*id).or_default().push(file);
                }
            }
            None => unassigned_files += 1,
        }
    }
    let stale = previous
        .components
        .iter()
        .filter(|component| {
            let current = member_hash(
                members
                    .remove(&component.id)
                    .unwrap_or_default()
                    .into_iter(),
            );
            current != component.member_hash
        })
        .map(|component| component.id)
        .collect();
    Staleness {
        stale,
        unassigned_files,
    }
}

/// Hash of a component's files and their contents, so any change to a member changes it.
/// Files must come in path order.
pub fn member_hash<'a>(files: impl Iterator<Item = &'a FileRow>) -> ContentHash {
    let mut hasher = blake3::Hasher::new();
    for file in files {
        hasher.update(file.path.as_bytes());
        hasher.update(&[0]);
        if let Some(hash) = &file.content_hash {
            hasher.update(hash.as_bytes());
        }
    }
    ContentHash::from_slice(hasher.finalize().as_bytes()).expect("blake3 gives 32 bytes")
}
