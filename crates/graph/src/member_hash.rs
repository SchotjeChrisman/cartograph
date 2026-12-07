//! The hash that says whether a component's files changed since it was mapped.

use crate::files::FileRow;
use crate::id::ContentHash;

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
