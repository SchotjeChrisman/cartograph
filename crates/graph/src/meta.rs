//! Small named values stored beside the graph, such as when it was indexed or the map's systems.

use rusqlite::{Connection, OptionalExtension, params};

use crate::error::Result;
use crate::store::{Reader, Writer};

impl Writer {
    /// Stores `value` under `key`, replacing what was there.
    pub fn put_meta(&mut self, key: &str, value: &str) -> Result<()> {
        put(&self.connection, key, value)
    }
}

impl Reader {
    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .connection
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?)
    }
}

/// Upserts one value; a transaction derefs to a connection, so writes inside one can use it too.
pub(crate) fn put(connection: &Connection, key: &str, value: &str) -> Result<()> {
    connection.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}
