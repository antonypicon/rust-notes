//! Esquema del índice y sus migraciones.
//!
//! La versión del esquema se guarda en `PRAGMA user_version`. Cada
//! migración lleva de la versión `i` a la `i + 1` y se aplica dentro de una
//! transacción junto con el cambio de versión: o se aplica entera o no se
//! aplica. Las migraciones publicadas no se modifican nunca; los cambios
//! de esquema se añaden al final.

use rusqlite::{Connection, Transaction};

use super::StorageError;

/// Migraciones en orden. `MIGRATIONS.len()` es la versión actual.
pub(super) const MIGRATIONS: &[&str] = &[
    // v1: notas con su huella, enlaces, etiquetas y propiedades.
    "CREATE TABLE meta (
         key   TEXT PRIMARY KEY,
         value TEXT NOT NULL
     ) WITHOUT ROWID;

     CREATE TABLE notes (
         id       INTEGER PRIMARY KEY,
         path     TEXT NOT NULL UNIQUE,
         size     INTEGER NOT NULL,
         mtime_ns INTEGER,
         hash     INTEGER NOT NULL,
         title    TEXT
     );

     CREATE TABLE links (
         note_id  INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
         position INTEGER NOT NULL,
         kind     INTEGER NOT NULL,
         target   TEXT NOT NULL,
         heading  TEXT,
         embed    INTEGER NOT NULL,
         line     INTEGER NOT NULL,
         PRIMARY KEY (note_id, position)
     ) WITHOUT ROWID;
     CREATE INDEX links_by_target ON links(target COLLATE NOCASE);

     CREATE TABLE tags (
         note_id  INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
         position INTEGER NOT NULL,
         tag      TEXT NOT NULL,
         PRIMARY KEY (note_id, position)
     ) WITHOUT ROWID;
     CREATE INDEX tags_by_tag ON tags(tag COLLATE NOCASE);

     -- Una fila por elemento; las listas vacías tienen una fila con value NULL.
     CREATE TABLE properties (
         note_id  INTEGER NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
         position INTEGER NOT NULL,
         item     INTEGER NOT NULL,
         key      TEXT NOT NULL,
         kind     INTEGER NOT NULL,
         value    TEXT,
         PRIMARY KEY (note_id, position, item)
     ) WITHOUT ROWID;
     CREATE INDEX properties_by_value ON properties(key, value COLLATE NOCASE);",
];

pub(super) fn latest() -> u32 {
    MIGRATIONS.len() as u32
}

pub(super) fn version(conn: &Connection) -> Result<u32, StorageError> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

/// Lleva el esquema a la última versión. Una base de datos de una versión
/// posterior (otra versión más nueva de la aplicación) se rechaza.
pub(super) fn migrate(conn: &mut Connection) -> Result<u32, StorageError> {
    let current = version(conn)?;
    if current > latest() {
        return Err(StorageError::NewerSchema(current));
    }
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let tx: Transaction<'_> = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", index as u32 + 1)?;
        tx.commit()?;
        tracing::info!(version = index + 1, "índice migrado");
    }
    Ok(latest())
}
