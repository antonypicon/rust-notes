//! Índice persistente del vault en SQLite (`.rust-notes/index.sqlite`).
//!
//! Solo guarda **datos derivados**: los archivos Markdown son la fuente de
//! verdad y todo lo que hay aquí puede reconstruirse a partir de ellos. Por
//! eso, ante una base de datos dañada o de una versión posterior, se borra y
//! se reconstruye; y si ni así se puede abrir (disco de solo lectura), se
//! trabaja con una base de datos en memoria.
//!
//! Para cada nota se guarda su huella (tamaño, fecha, hash) y su resumen
//! ([`NoteSummary`]): así, al abrir el vault solo se vuelven a leer las
//! notas que cambiaron desde la última vez (indexado incremental).
//!
//! No depende de egui y no se usa desde el hilo de la UI: lo posee el hilo
//! del indexador (`services::indexer`).

mod migrations;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, ErrorCode, OptionalExtension, params};

use crate::core::VaultPath;
use crate::core::analysis::LinkKind;
use crate::core::frontmatter::PropValue;
use crate::core::graph::{LinkSummary, NoteSummary};

/// Nombre del archivo dentro de `.rust-notes/`.
pub const INDEX_FILE: &str = "index.sqlite";

/// Versión del análisis de notas. Si cambia la forma de extraer enlaces,
/// etiquetas o propiedades, se incrementa y el índice se recalcula entero.
pub const ANALYZER_VERSION: &str = "1";

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("error de SQLite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("error de E/S en {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("el índice es de una versión posterior ({0})")]
    NewerSchema(u32),
    #[error("comprobación de integridad fallida: {0}")]
    Corrupt(String),
}

impl StorageError {
    /// ¿Se arregla borrando el archivo y empezando de cero?
    fn is_recoverable(&self) -> bool {
        match self {
            Self::NewerSchema(_) | Self::Corrupt(_) => true,
            Self::Sqlite(e) => matches!(
                e.sqlite_error_code(),
                Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
            ),
            Self::Io { .. } => false,
        }
    }
}

/// Huella de un archivo para decidir si hay que volver a analizarlo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    /// Nanosegundos desde 1970 (si el sistema de archivos los da).
    pub mtime_ns: Option<i64>,
    pub hash: u64,
}

impl Stamp {
    /// ¿Coinciden tamaño y fecha? (Comprobación rápida, sin leer el archivo.)
    pub fn same_metadata(&self, size: u64, modified: Option<SystemTime>) -> bool {
        self.size == size && self.mtime_ns.is_some() && self.mtime_ns == mtime_ns(modified)
    }
}

pub fn mtime_ns(modified: Option<SystemTime>) -> Option<i64> {
    let since = modified?.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(since.as_nanos()).ok()
}

/// Cambio a aplicar en el índice.
#[derive(Debug, Clone)]
pub enum IndexChange {
    Upsert {
        path: VaultPath,
        stamp: Stamp,
        summary: NoteSummary,
    },
    /// Mismo contenido, otra fecha: solo se actualiza la huella.
    Touch {
        path: VaultPath,
        stamp: Stamp,
    },
    Remove(VaultPath),
}

/// Contenido completo del índice al abrirlo.
#[derive(Debug, Default)]
pub struct Snapshot {
    pub stamps: HashMap<VaultPath, Stamp>,
    pub notes: HashMap<VaultPath, NoteSummary>,
}

pub struct Index {
    conn: Connection,
    /// `None` si es una base de datos en memoria (no persistente).
    path: Option<PathBuf>,
}

impl std::fmt::Debug for Index {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Index").field("path", &self.path).finish()
    }
}

impl Index {
    /// Abre (o crea) el índice en `path`. Si está dañado o es de una
    /// versión posterior, lo borra y lo crea de nuevo.
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        match Self::open_file(path) {
            Err(err) if err.is_recoverable() => {
                tracing::warn!(%err, "índice inutilizable: se reconstruye");
                remove_database(path)?;
                Self::open_file(path)
            }
            other => other,
        }
    }

    /// Abre el índice o, si no es posible, uno en memoria (devuelve también
    /// el motivo). Solo falla si tampoco se puede crear en memoria.
    pub fn open_or_memory(path: &Path) -> Result<(Self, Option<StorageError>), StorageError> {
        match Self::open(path) {
            Ok(index) => Ok((index, None)),
            Err(err) => {
                tracing::warn!(%err, "índice en memoria: no se pudo abrir en disco");
                Ok((Self::in_memory()?, Some(err)))
            }
        }
    }

    pub fn in_memory() -> Result<Self, StorageError> {
        let mut conn = Connection::open_in_memory()?;
        Self::prepare(&mut conn)?;
        Ok(Self { conn, path: None })
    }

    fn open_file(path: &Path) -> Result<Self, StorageError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|source| StorageError::Io {
                path: dir.to_path_buf(),
                source,
            })?;
        }
        let mut conn = Connection::open(path)?;
        // WAL: escrituras atómicas y lecturas sin bloquear; NORMAL basta
        // para datos que se pueden reconstruir.
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        let check: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        if check != "ok" {
            return Err(StorageError::Corrupt(check));
        }
        Self::prepare(&mut conn)?;
        Ok(Self {
            conn,
            path: Some(path.to_path_buf()),
        })
    }

    fn prepare(conn: &mut Connection) -> Result<(), StorageError> {
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        migrations::migrate(conn)?;
        let analyzer: Option<String> = conn
            .query_row("SELECT value FROM meta WHERE key = 'analyzer'", [], |r| {
                r.get(0)
            })
            .optional()?;
        if analyzer.as_deref() != Some(ANALYZER_VERSION) {
            // Los resúmenes se calcularon con otras reglas: se descartan.
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM notes", [])?;
            tx.execute(
                "INSERT INTO meta (key, value) VALUES ('analyzer', ?1)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                [ANALYZER_VERSION],
            )?;
            tx.commit()?;
        }
        Ok(())
    }

    pub fn is_persistent(&self) -> bool {
        self.path.is_some()
    }

    pub fn schema_version(&self) -> Result<u32, StorageError> {
        migrations::version(&self.conn)
    }

    /// Lee todo el índice.
    pub fn load(&self) -> Result<Snapshot, StorageError> {
        let mut by_id: HashMap<i64, VaultPath> = HashMap::new();
        let mut snapshot = Snapshot::default();

        let mut stmt = self
            .conn
            .prepare("SELECT id, path, size, mtime_ns, hash, title FROM notes")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        })?;
        for row in rows {
            let (id, path, size, mtime_ns, hash, title) = row?;
            // Una ruta que ya no es válida (índice manipulado) se ignora:
            // la nota se volverá a indexar.
            let Ok(path) = VaultPath::parse(&path) else {
                continue;
            };
            snapshot.stamps.insert(
                path.clone(),
                Stamp {
                    size: size as u64,
                    mtime_ns,
                    hash: hash as u64,
                },
            );
            snapshot.notes.insert(
                path.clone(),
                NoteSummary {
                    title,
                    ..NoteSummary::default()
                },
            );
            by_id.insert(id, path);
        }

        let mut stmt = self.conn.prepare(
            "SELECT note_id, kind, target, heading, embed, line FROM links ORDER BY note_id, position",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, bool>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })?;
        for row in rows {
            let (id, kind, target, heading, embed, line) = row?;
            if let Some(n) = by_id.get(&id).and_then(|p| snapshot.notes.get_mut(p)) {
                n.links.push(LinkSummary {
                    kind: if kind == 0 {
                        LinkKind::Wiki
                    } else {
                        LinkKind::Markdown
                    },
                    target,
                    heading,
                    embed,
                    line: line.max(0) as usize,
                });
            }
        }

        let mut stmt = self
            .conn
            .prepare("SELECT note_id, tag FROM tags ORDER BY note_id, position")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (id, tag) = row?;
            if let Some(n) = by_id.get(&id).and_then(|p| snapshot.notes.get_mut(p)) {
                n.tags.push(tag);
            }
        }

        let mut stmt = self.conn.prepare(
            "SELECT note_id, position, key, kind, value FROM properties
             ORDER BY note_id, position, item",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?;
        let mut last: Option<(i64, i64)> = None;
        for row in rows {
            let (id, position, key, kind, value) = row?;
            let Some(n) = by_id.get(&id).and_then(|p| snapshot.notes.get_mut(p)) else {
                continue;
            };
            let same = last == Some((id, position));
            last = Some((id, position));
            match (kind, same, n.properties.last_mut()) {
                (1, true, Some((_, PropValue::List(items)))) => items.extend(value),
                (1, _, _) => n
                    .properties
                    .push((key, PropValue::List(value.into_iter().collect()))),
                (2, _, _) => n
                    .properties
                    .push((key, PropValue::Complex(value.unwrap_or_default()))),
                _ => n
                    .properties
                    .push((key, PropValue::Text(value.unwrap_or_default()))),
            }
        }
        Ok(snapshot)
    }

    /// Aplica los cambios en una sola transacción: o todos o ninguno.
    pub fn apply(&mut self, changes: &[IndexChange]) -> Result<(), StorageError> {
        if changes.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut remove = tx.prepare("DELETE FROM notes WHERE path = ?1")?;
            let mut touch =
                tx.prepare("UPDATE notes SET size = ?2, mtime_ns = ?3, hash = ?4 WHERE path = ?1")?;
            let mut upsert = tx.prepare(
                "INSERT INTO notes (path, size, mtime_ns, hash, title) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (path) DO UPDATE SET size = excluded.size,
                     mtime_ns = excluded.mtime_ns, hash = excluded.hash, title = excluded.title
                 RETURNING id",
            )?;
            let mut clear_links = tx.prepare("DELETE FROM links WHERE note_id = ?1")?;
            let mut clear_tags = tx.prepare("DELETE FROM tags WHERE note_id = ?1")?;
            let mut clear_props = tx.prepare("DELETE FROM properties WHERE note_id = ?1")?;
            let mut link = tx.prepare(
                "INSERT INTO links (note_id, position, kind, target, heading, embed, line)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            let mut tag =
                tx.prepare("INSERT INTO tags (note_id, position, tag) VALUES (?1, ?2, ?3)")?;
            let mut prop = tx.prepare(
                "INSERT INTO properties (note_id, position, item, key, kind, value)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;

            for change in changes {
                match change {
                    IndexChange::Remove(path) => {
                        remove.execute([path.as_str()])?;
                    }
                    IndexChange::Touch { path, stamp } => {
                        touch.execute(params![
                            path.as_str(),
                            stamp.size as i64,
                            stamp.mtime_ns,
                            stamp.hash as i64
                        ])?;
                    }
                    IndexChange::Upsert {
                        path,
                        stamp,
                        summary,
                    } => {
                        let id: i64 = upsert.query_row(
                            params![
                                path.as_str(),
                                stamp.size as i64,
                                stamp.mtime_ns,
                                stamp.hash as i64,
                                summary.title
                            ],
                            |r| r.get(0),
                        )?;
                        clear_links.execute([id])?;
                        clear_tags.execute([id])?;
                        clear_props.execute([id])?;
                        for (i, l) in summary.links.iter().enumerate() {
                            let kind = match l.kind {
                                LinkKind::Wiki => 0,
                                LinkKind::Markdown => 1,
                            };
                            link.execute(params![
                                id,
                                i as i64,
                                kind,
                                l.target,
                                l.heading,
                                l.embed,
                                l.line as i64
                            ])?;
                        }
                        for (i, t) in summary.tags.iter().enumerate() {
                            tag.execute(params![id, i as i64, t])?;
                        }
                        for (i, (key, value)) in summary.properties.iter().enumerate() {
                            let rows: Vec<(i64, Option<&str>)> = match value {
                                PropValue::Text(t) => vec![(0, Some(t))],
                                PropValue::Complex(t) => vec![(2, Some(t))],
                                PropValue::List(items) if items.is_empty() => vec![(1, None)],
                                PropValue::List(items) => {
                                    items.iter().map(|v| (1, Some(v.as_str()))).collect()
                                }
                            };
                            for (item, (kind, value)) in rows.into_iter().enumerate() {
                                prop.execute(params![id, i as i64, item as i64, key, kind, value])?;
                            }
                        }
                    }
                }
            }
        }
        tx.commit()?;
        Ok(())
    }
}

/// Borra la base de datos y sus archivos auxiliares de WAL.
fn remove_database(path: &Path) -> Result<(), StorageError> {
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        let file = PathBuf::from(file);
        match std::fs::remove_file(&file) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => return Err(StorageError::Io { path: file, source }),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::analysis::analyze;

    fn p(s: &str) -> VaultPath {
        VaultPath::parse(s).unwrap()
    }

    fn stamp(hash: u64) -> Stamp {
        Stamp {
            size: 10,
            mtime_ns: Some(5),
            hash,
        }
    }

    const NOTE: &str = "---\nstatus: borrador\naliases: []\nlista: [a, b]\nx:\n  y: 1\n---\n# Título\n[[Otra#h]] ![](img.png) #rust";

    #[test]
    fn roundtrip_and_incremental_changes() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(".rust-notes").join(INDEX_FILE);
        let summary = NoteSummary::from(&analyze(NOTE));
        {
            let mut index = Index::open(&file).unwrap();
            assert!(index.is_persistent());
            assert_eq!(index.schema_version().unwrap(), migrations::latest());
            index
                .apply(&[
                    IndexChange::Upsert {
                        path: p("a.md"),
                        stamp: stamp(1),
                        summary: summary.clone(),
                    },
                    IndexChange::Upsert {
                        path: p("b.md"),
                        stamp: stamp(2),
                        summary: NoteSummary::default(),
                    },
                ])
                .unwrap();
        }
        let mut index = Index::open(&file).unwrap();
        let snap = index.load().unwrap();
        assert_eq!(snap.notes[&p("a.md")], summary, "ida y vuelta exacta");
        assert_eq!(snap.stamps[&p("b.md")], stamp(2));

        // Reindexar una nota reemplaza (no acumula) sus enlaces.
        index
            .apply(&[
                IndexChange::Upsert {
                    path: p("a.md"),
                    stamp: stamp(3),
                    summary: NoteSummary::from(&analyze("[[Solo]]")),
                },
                IndexChange::Touch {
                    path: p("b.md"),
                    stamp: stamp(4),
                },
                IndexChange::Remove(p("nunca-existió.md")),
            ])
            .unwrap();
        let snap = index.load().unwrap();
        assert_eq!(snap.notes[&p("a.md")].links.len(), 1);
        assert!(snap.notes[&p("a.md")].properties.is_empty());
        assert_eq!(snap.stamps[&p("b.md")].hash, 4);
        index.apply(&[IndexChange::Remove(p("a.md"))]).unwrap();
        let count: i64 = index
            .conn
            .query_row("SELECT count(*) FROM links", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0, "borrado en cascada");
    }

    #[test]
    fn corrupt_or_newer_index_is_rebuilt() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(INDEX_FILE);
        std::fs::write(
            &file,
            b"esto no es una base de datos SQLite, pero es larga".repeat(200),
        )
        .unwrap();
        let index = Index::open(&file).unwrap();
        assert!(index.load().unwrap().notes.is_empty());
        drop(index);

        let conn = Connection::open(&file).unwrap();
        conn.pragma_update(None, "user_version", 99).unwrap();
        drop(conn);
        let index = Index::open(&file).unwrap();
        assert_eq!(index.schema_version().unwrap(), migrations::latest());
    }

    #[test]
    fn analyzer_change_discards_summaries() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(INDEX_FILE);
        let mut index = Index::open(&file).unwrap();
        index
            .apply(&[IndexChange::Upsert {
                path: p("a.md"),
                stamp: stamp(1),
                summary: NoteSummary::default(),
            }])
            .unwrap();
        index
            .conn
            .execute("UPDATE meta SET value = 'viejo' WHERE key = 'analyzer'", [])
            .unwrap();
        drop(index);
        let index = Index::open(&file).unwrap();
        assert!(index.load().unwrap().notes.is_empty());
    }

    #[test]
    fn unwritable_location_falls_back_to_memory() {
        let dir = tempfile::tempdir().unwrap();
        // Un archivo donde debería ir la carpeta: no se puede crear.
        std::fs::write(dir.path().join("bloqueo"), "").unwrap();
        let (index, err) =
            Index::open_or_memory(&dir.path().join("bloqueo").join(INDEX_FILE)).unwrap();
        assert!(err.is_some());
        assert!(!index.is_persistent());
        assert!(index.load().unwrap().notes.is_empty());
    }

    #[test]
    fn stamps_compare_metadata() {
        let t = UNIX_EPOCH + std::time::Duration::from_nanos(5);
        assert!(stamp(1).same_metadata(10, Some(t)));
        assert!(!stamp(1).same_metadata(11, Some(t)));
        assert!(!stamp(1).same_metadata(10, None));
    }
}
