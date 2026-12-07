//! Saving one system of the map on its own, so a mapping run keeps every system it finished even
//! when a later one fails or the run is stopped.

use std::collections::HashSet;

use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};

use crate::components::{
    Component, ComponentId, Description, insert_component, upsert_description,
};
use crate::error::Result;
use crate::id::ContentHash;
use crate::jobs::JobRef;
use crate::loader::mark_component_and_ancestors_stale;
use crate::meta;
use crate::store::Writer;

/// A file and the leaf component it is placed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedFile {
    pub path: String,
    pub component: ComponentId,
    /// The content the map was made from; if the file has changed since, its leaf is saved stale.
    pub content_hash: Option<ContentHash>,
}

/// One system with every part below it, as it should be stored.
#[derive(Debug, Clone, Copy)]
pub struct SystemSubtree<'a> {
    /// The stored system this one replaces; it and everything under it are removed first.
    pub replaces: Option<ComponentId>,
    /// The system itself and all its parts.
    pub components: &'a [Component],
    pub files: &'a [PlacedFile],
    pub descriptions: &'a [Description],
}

impl Writer {
    /// Replaces one system's subtree and stores `meta` with it, in one transaction, but only
    /// while `job` still holds its claim. Other systems, their files, flags and descriptions
    /// stay as they are. Descriptions of removed ids go; those of ids that come back are kept
    /// unless `subtree` brings new ones.
    pub fn save_system(
        &mut self,
        job: JobRef,
        subtree: &SystemSubtree,
        meta: &[(&str, &str)],
    ) -> Result<()> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        job.require_claimed(&transaction)?;
        let removed = match subtree.replaces {
            Some(system) => remove_subtree(&transaction, system)?,
            None => Vec::new(),
        };
        for component in subtree.components {
            insert_component(&transaction, component)?;
        }
        for file in subtree.files {
            place_file(&transaction, file)?;
        }
        let kept: HashSet<i64> = subtree.components.iter().map(|c| c.id.0).collect();
        for id in removed.iter().filter(|id| !kept.contains(id)) {
            transaction.execute("DELETE FROM descriptions WHERE component_id = ?1", [id])?;
        }
        for description in subtree.descriptions {
            upsert_description(&transaction, description)?;
        }
        for (key, value) in meta {
            meta::put(&transaction, key, value)?;
        }
        Ok(transaction.commit()?)
    }
}

/// Deletes `system` and its descendants and unplaces their files; returns the deleted ids.
fn remove_subtree(transaction: &Transaction, system: ComponentId) -> Result<Vec<i64>> {
    let ids: Vec<i64> = transaction
        .prepare(
            "WITH RECURSIVE subtree(id) AS (
                 SELECT ?1
                 UNION
                 SELECT components.id FROM components JOIN subtree ON components.parent_id = subtree.id
             )
             SELECT id FROM subtree",
        )?
        .query_map([system.0], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in &ids {
        transaction.execute(
            "UPDATE files SET component_id = NULL WHERE component_id = ?1",
            [id],
        )?;
        transaction.execute("DELETE FROM components WHERE id = ?1", [id])?;
    }
    Ok(ids)
}

fn place_file(transaction: &Transaction, file: &PlacedFile) -> Result<()> {
    let current: Option<Option<Vec<u8>>> = transaction
        .query_row(
            "UPDATE files SET component_id = ?1 WHERE path = ?2 RETURNING content_hash",
            params![file.component.0, file.path],
            |row| row.get(0),
        )
        .optional()?;
    let mapped_from = file.content_hash.map(|hash| hash.as_bytes().to_vec());
    if current != Some(mapped_from) {
        mark_component_and_ancestors_stale(transaction, file.component.0)?;
    }
    Ok(())
}
