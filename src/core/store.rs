//! Acceso a los archivos del vault: lectura, escritura atómica con detección de
//! conflictos y operaciones sobre entradas (crear, renombrar, mover, eliminar).
//!
//! Garantías:
//! * Toda ruta entra como [`VaultPath`] (validada): no se puede salir del vault.
//! * Las escrituras son atómicas: archivo temporal oculto en la misma carpeta,
//!   `fsync`, y `rename` sobre el destino. Un corte de luz deja el archivo
//!   antiguo o el nuevo, nunca uno a medias.
//! * Guardar con [`SaveMode::IfUnchanged`] falla con [`StoreError::Conflict`] si
//!   el archivo cambió en disco desde que se leyó: nunca se sobrescriben en
//!   silencio cambios externos.
//! * Eliminar mueve a `.rust-notes/trash/`: es recuperable.
//! * El formato del archivo (BOM, CRLF/LF) se conserva al guardar.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::vault::{META_DIR, is_note_name};
use super::{PathError, VaultPath};

/// Tamaño máximo de nota que se abre como texto.
pub const MAX_NOTE_BYTES: u64 = 32 * 1024 * 1024;
const TRASH_DIR: &str = "trash";
const BACKUP_DIR: &str = "backups";
/// Como mucho una copia de seguridad por nota en este intervalo.
const BACKUP_INTERVAL_MS: u128 = 10 * 60 * 1000;
/// Copias que se conservan por nota.
const BACKUP_KEEP: usize = 10;
const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";
const DEFAULT_NOTE_NAME: &str = "Sin título";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("error de E/S en «{}»: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("«{0}» no es texto UTF-8")]
    NotUtf8(VaultPath),
    #[error("«{path}» es demasiado grande ({size} bytes)")]
    TooLarge { path: VaultPath, size: u64 },
    #[error("ya existe «{0}»")]
    AlreadyExists(VaultPath),
    #[error("«{0}» no existe")]
    NotFound(VaultPath),
    #[error("«{0}» ha cambiado en disco desde que se abrió")]
    Conflict(VaultPath),
    #[error("nombre no válido «{name}»: {reason}")]
    InvalidName { name: String, reason: &'static str },
    #[error("movimiento no válido: {0}")]
    InvalidMove(&'static str),
    #[error(transparent)]
    Path(#[from] PathError),
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> StoreError + '_ {
    move |source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    }
}

// --------------------------------------------------------------- huella

/// Huella del contenido en disco. La comparación usa longitud + hash del
/// contenido (la resolución de `mtime` varía entre sistemas de archivos).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fingerprint {
    pub len: u64,
    pub hash: u64,
    pub modified: Option<SystemTime>,
}

impl Fingerprint {
    pub fn of(bytes: &[u8], modified: Option<SystemTime>) -> Self {
        Self {
            len: bytes.len() as u64,
            hash: fnv1a(bytes),
            modified,
        }
    }

    /// ¿Mismo contenido? (ignora `modified`).
    pub fn same_content(&self, other: &Self) -> bool {
        self.len == other.len && self.hash == other.hash
    }
}

/// FNV-1a de 64 bits: estable entre versiones y plataformas, sin dependencias.
/// No es criptográfico; solo detecta cambios.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

// --------------------------------------------------------------- formato

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineEnding {
    #[default]
    Lf,
    CrLf,
}

impl LineEnding {
    pub fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::CrLf => "CRLF",
        }
    }
}

/// Detalles de codificación que se conservan al guardar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextFormat {
    pub bom: bool,
    pub line_ending: LineEnding,
}

/// Nota leída de disco. `text` usa siempre `\n`; el formato original va aparte.
#[derive(Debug, Clone)]
pub struct LoadedNote {
    pub text: String,
    pub format: TextFormat,
    pub fingerprint: Fingerprint,
}

/// Decodifica bytes de disco: quita BOM, detecta y normaliza CRLF.
pub fn decode(path: &VaultPath, bytes: &[u8]) -> Result<(String, TextFormat), StoreError> {
    let (bom, body) = match bytes.strip_prefix(UTF8_BOM) {
        Some(rest) => (true, rest),
        None => (false, bytes),
    };
    let text = std::str::from_utf8(body).map_err(|_| StoreError::NotUtf8(path.clone()))?;
    let line_ending = if text.contains("\r\n") {
        LineEnding::CrLf
    } else {
        LineEnding::Lf
    };
    let text = match line_ending {
        LineEnding::CrLf => text.replace("\r\n", "\n"),
        LineEnding::Lf => text.to_owned(),
    };
    Ok((text, TextFormat { bom, line_ending }))
}

/// Inverso de [`decode`].
pub fn encode(text: &str, format: TextFormat) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 3);
    if format.bom {
        out.extend_from_slice(UTF8_BOM);
    }
    match format.line_ending {
        LineEnding::Lf => out.extend_from_slice(text.as_bytes()),
        LineEnding::CrLf => out.extend_from_slice(text.replace('\n', "\r\n").as_bytes()),
    }
    out
}

// --------------------------------------------------------------- nombres

/// Valida un nombre de archivo o carpeta de forma portable (Windows incluido).
pub fn validate_name(name: &str) -> Result<(), StoreError> {
    let fail = |reason| {
        Err(StoreError::InvalidName {
            name: name.to_owned(),
            reason,
        })
    };
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return fail("está vacío");
    }
    if trimmed != name {
        return fail("empieza o termina con espacios");
    }
    if name.starts_with('.') {
        return fail("no puede empezar por un punto");
    }
    if name.ends_with('.') {
        return fail("no puede terminar en punto");
    }
    if name.len() > 255 {
        return fail("es demasiado largo");
    }
    if name.chars().any(|c| {
        matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()
    }) {
        return fail("contiene caracteres no permitidos (/ \\ : * ? \" < > |)");
    }
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        return fail("es un nombre reservado del sistema");
    }
    Ok(())
}

/// Nombre de archivo para una nota: añade `.md` si no tiene extensión de nota.
pub fn note_file_name(name: &str) -> String {
    if is_note_name(name) {
        name.to_owned()
    } else {
        format!("{name}.md")
    }
}

// --------------------------------------------------------------- almacén

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveMode {
    /// Solo si el contenido en disco coincide con la huella dada.
    IfUnchanged(Fingerprint),
    /// Solo si el archivo no existe.
    CreateNew,
    /// Incondicional (el usuario eligió conservar su versión).
    Overwrite,
}

/// Resultado de comparar una nota abierta con su versión en disco. `T` es
/// la forma del contenido nuevo (los servicios lo preparan para el editor).
#[derive(Debug, Clone)]
pub enum DiskCheck<T = LoadedNote> {
    Unchanged,
    Modified(T),
    Deleted,
}

impl<T> DiskCheck<T> {
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> DiskCheck<U> {
        match self {
            Self::Unchanged => DiskCheck::Unchanged,
            Self::Modified(t) => DiskCheck::Modified(f(t)),
            Self::Deleted => DiskCheck::Deleted,
        }
    }
}

/// Contadores para nombres únicos de temporales dentro del proceso.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Operaciones de archivo sobre un vault. Barato de clonar: se envía a hilos.
#[derive(Debug, Clone)]
pub struct NoteStore {
    root: PathBuf,
}

impl NoteStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn full(&self, path: &VaultPath) -> PathBuf {
        path.to_fs(&self.root)
    }

    pub fn read(&self, path: &VaultPath) -> Result<LoadedNote, StoreError> {
        let full = self.full(path);
        let metadata = fs::metadata(&full).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => StoreError::NotFound(path.clone()),
            _ => io_err(&full)(e),
        })?;
        if metadata.len() > MAX_NOTE_BYTES {
            return Err(StoreError::TooLarge {
                path: path.clone(),
                size: metadata.len(),
            });
        }
        let bytes = fs::read(&full).map_err(io_err(&full))?;
        let (text, format) = decode(path, &bytes)?;
        Ok(LoadedNote {
            text,
            format,
            fingerprint: Fingerprint::of(&bytes, metadata.modified().ok()),
        })
    }

    /// Compara la versión en disco con la huella conocida.
    pub fn check(&self, path: &VaultPath, known: &Fingerprint) -> Result<DiskCheck, StoreError> {
        match self.read(path) {
            Ok(loaded) if loaded.fingerprint.same_content(known) => Ok(DiskCheck::Unchanged),
            Ok(loaded) => Ok(DiskCheck::Modified(loaded)),
            Err(StoreError::NotFound(_)) => Ok(DiskCheck::Deleted),
            Err(e) => Err(e),
        }
    }

    /// Guarda `text` con `format` y devuelve la nueva huella.
    pub fn save(
        &self,
        path: &VaultPath,
        text: &str,
        format: TextFormat,
        mode: SaveMode,
    ) -> Result<Fingerprint, StoreError> {
        let full = self.full(path);
        match mode {
            SaveMode::IfUnchanged(expected) => match fs::read(&full) {
                Ok(current) if Fingerprint::of(&current, None).same_content(&expected) => {}
                Ok(_) => return Err(StoreError::Conflict(path.clone())),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Err(StoreError::Conflict(path.clone()));
                }
                Err(e) => return Err(io_err(&full)(e)),
            },
            SaveMode::CreateNew if full.exists() => {
                return Err(StoreError::AlreadyExists(path.clone()));
            }
            SaveMode::CreateNew | SaveMode::Overwrite => {}
        }
        let bytes = encode(text, format);
        write_atomic(&full, &bytes)?;
        let modified = fs::metadata(&full).and_then(|m| m.modified()).ok();
        Ok(Fingerprint::of(&bytes, modified))
    }

    /// Crea una nota vacía con nombre único (`Sin título`, `Sin título 1`…)
    /// o con `name` si se indica.
    pub fn create_note(
        &self,
        parent: &VaultPath,
        name: Option<&str>,
    ) -> Result<VaultPath, StoreError> {
        self.ensure_folder(parent)?;
        if let Some(name) = name {
            validate_name(name)?;
            let path = parent.join(&note_file_name(name))?;
            self.create_empty_file(&path)?;
            return Ok(path);
        }
        for n in 0..10_000 {
            let base = match n {
                0 => DEFAULT_NOTE_NAME.to_owned(),
                n => format!("{DEFAULT_NOTE_NAME} {n}"),
            };
            let path = parent.join(&note_file_name(&base))?;
            match self.create_empty_file(&path) {
                Ok(()) => return Ok(path),
                Err(StoreError::AlreadyExists(_)) => continue,
                Err(e) => return Err(e),
            }
        }
        Err(StoreError::AlreadyExists(parent.join(DEFAULT_NOTE_NAME)?))
    }

    /// Crea una nota vacía exactamente en `path`, con las carpetas que
    /// falten (al seguir un enlace a una nota que aún no existe).
    pub fn create_note_at(&self, path: &VaultPath) -> Result<VaultPath, StoreError> {
        validate_name(path.file_name())?;
        let parent = path.parent().unwrap_or_else(VaultPath::root);
        let path = parent.join(&note_file_name(path.file_name()))?;
        let dir = self.full(&parent);
        fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        self.create_empty_file(&path)?;
        Ok(path)
    }

    pub fn create_folder(&self, parent: &VaultPath, name: &str) -> Result<VaultPath, StoreError> {
        validate_name(name)?;
        self.ensure_folder(parent)?;
        let path = parent.join(name)?;
        let full = self.full(&path);
        fs::create_dir(&full).map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => StoreError::AlreadyExists(path.clone()),
            _ => io_err(&full)(e),
        })?;
        Ok(path)
    }

    /// Renombra dentro de la misma carpeta. Para notas, si `new_name` no tiene
    /// extensión de nota se conserva la original.
    pub fn rename(&self, from: &VaultPath, new_name: &str) -> Result<VaultPath, StoreError> {
        validate_name(new_name)?;
        let full_from = self.full(from);
        if !full_from.exists() || from.is_root() {
            return Err(StoreError::NotFound(from.clone()));
        }
        let name =
            if full_from.is_file() && is_note_name(from.file_name()) && !is_note_name(new_name) {
                format!(
                    "{new_name}.{}",
                    from.extension().unwrap_or_else(|| "md".to_owned())
                )
            } else {
                new_name.to_owned()
            };
        let parent = from.parent().unwrap_or_else(VaultPath::root);
        let to = parent.join(&name)?;
        if to == *from {
            return Ok(to);
        }
        self.rename_entry(from, &to)?;
        Ok(to)
    }

    /// Mueve `from` dentro de la carpeta `to_folder` conservando el nombre.
    pub fn move_to(
        &self,
        from: &VaultPath,
        to_folder: &VaultPath,
    ) -> Result<VaultPath, StoreError> {
        if from.is_root() {
            return Err(StoreError::InvalidMove(
                "no se puede mover la raíz del vault",
            ));
        }
        if to_folder == from
            || to_folder
                .as_str()
                .starts_with(&format!("{}/", from.as_str()))
        {
            return Err(StoreError::InvalidMove(
                "una carpeta no puede moverse dentro de sí misma",
            ));
        }
        self.ensure_folder(to_folder)?;
        let to = to_folder.join(from.file_name())?;
        if to == *from {
            return Ok(to);
        }
        self.rename_entry(from, &to)?;
        Ok(to)
    }

    /// Trae un archivo externo (imagen, PDF…) a la carpeta `folder` del vault
    /// con un nombre libre (`foto.png`, `foto 1.png`…). Si `source` ya está
    /// dentro del vault no se copia: se devuelve su ruta.
    pub fn import(&self, source: &Path, folder: &VaultPath) -> Result<VaultPath, StoreError> {
        let canonical = fs::canonicalize(source).map_err(io_err(source))?;
        if !canonical.is_file() {
            return Err(StoreError::Io {
                path: source.to_path_buf(),
                source: std::io::Error::other("no es un archivo"),
            });
        }
        let root = fs::canonicalize(&self.root).map_err(io_err(&self.root))?;
        if let Ok(inside) = VaultPath::from_fs(&root, &canonical) {
            return Ok(inside);
        }
        let dir = self.full(folder);
        fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        let name = canonical
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| StoreError::InvalidName {
                name: canonical.display().to_string(),
                reason: "el nombre no es UTF-8",
            })?;
        validate_name(name)?;
        let (stem, ext) = match name.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
            _ => (name, String::new()),
        };
        for n in 0..10_000 {
            let candidate = match n {
                0 => name.to_owned(),
                n => format!("{stem} {n}{ext}"),
            };
            let path = folder.join(&candidate)?;
            let full = self.full(&path);
            // `create_new` reserva el nombre sin carreras con otro proceso.
            let mut target = match OpenOptions::new().write(true).create_new(true).open(&full) {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(io_err(&full)(e)),
            };
            let copied = fs::File::open(&canonical)
                .and_then(|mut src| std::io::copy(&mut src, &mut target))
                .and_then(|_| target.sync_all());
            if let Err(e) = copied {
                drop(target);
                let _ = fs::remove_file(&full);
                return Err(io_err(&full)(e));
            }
            return Ok(path);
        }
        Err(StoreError::AlreadyExists(folder.join(name)?))
    }

    /// Copia la versión en disco de `path` a
    /// `.rust-notes/backups/<ruta>/<milisegundos>.md`, salvo que la última
    /// copia sea más reciente que [`BACKUP_INTERVAL_MS`]; conserva las
    /// [`BACKUP_KEEP`] últimas. Devuelve la copia creada, si la hay.
    pub fn backup(&self, path: &VaultPath) -> Result<Option<PathBuf>, StoreError> {
        let full = self.full(path);
        if !full.is_file() {
            return Ok(None);
        }
        let dir = path.to_fs(&self.root.join(META_DIR).join(BACKUP_DIR));
        let mut stamps: Vec<u128> = fs::read_dir(&dir)
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|e| e.path().file_stem()?.to_str()?.parse().ok())
                    .collect()
            })
            .unwrap_or_default();
        stamps.sort_unstable();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or_default();
        if stamps
            .last()
            .is_some_and(|&last| now.saturating_sub(last) < BACKUP_INTERVAL_MS)
        {
            return Ok(None);
        }
        fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        let target = dir.join(format!("{now}.md"));
        fs::copy(&full, &target).map_err(io_err(&target))?;
        let excess = (stamps.len() + 1).saturating_sub(BACKUP_KEEP);
        for old in &stamps[..excess] {
            let _ = fs::remove_file(dir.join(format!("{old}.md")));
        }
        Ok(Some(target))
    }

    /// Copias de seguridad de `path`, de la más reciente a la más antigua:
    /// (milisegundos desde 1970, tamaño en bytes).
    pub fn backups(&self, path: &VaultPath) -> Vec<(u128, u64)> {
        let dir = path.to_fs(&self.root.join(META_DIR).join(BACKUP_DIR));
        let mut list: Vec<(u128, u64)> = fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|e| {
                        let stamp = e.path().file_stem()?.to_str()?.parse().ok()?;
                        Some((stamp, e.metadata().ok()?.len()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        list.sort_unstable_by_key(|&(stamp, _)| std::cmp::Reverse(stamp));
        list
    }

    /// Texto de la copia `stamp` de `path` (ver [`Self::backups`]).
    pub fn read_backup(&self, path: &VaultPath, stamp: u128) -> Result<String, StoreError> {
        let full = path
            .to_fs(&self.root.join(META_DIR).join(BACKUP_DIR))
            .join(format!("{stamp}.md"));
        let bytes = fs::read(&full).map_err(io_err(&full))?;
        if bytes.len() as u64 > MAX_NOTE_BYTES {
            return Err(StoreError::TooLarge {
                path: path.clone(),
                size: bytes.len() as u64,
            });
        }
        decode(path, &bytes).map(|(text, _)| text)
    }

    /// Mueve la entrada a `.rust-notes/trash/<marca de tiempo>/<ruta>`.
    /// Devuelve la ruta absoluta en la papelera.
    pub fn delete(&self, path: &VaultPath) -> Result<PathBuf, StoreError> {
        let full = self.full(path);
        if path.is_root() || fs::symlink_metadata(&full).is_err() {
            return Err(StoreError::NotFound(path.clone()));
        }
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or_default();
        let bucket = self
            .root
            .join(META_DIR)
            .join(TRASH_DIR)
            .join(stamp.to_string());
        let target = path.to_fs(&bucket);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(io_err(parent))?;
        }
        fs::rename(&full, &target).map_err(io_err(&full))?;
        Ok(target)
    }

    /// Mueve `from` exactamente a `to` (deshace un renombrado o movimiento).
    pub fn relocate(&self, from: &VaultPath, to: &VaultPath) -> Result<(), StoreError> {
        self.rename_entry(from, to)
    }

    fn rename_entry(&self, from: &VaultPath, to: &VaultPath) -> Result<(), StoreError> {
        let (full_from, full_to) = (self.full(from), self.full(to));
        if !full_from.exists() {
            return Err(StoreError::NotFound(from.clone()));
        }
        // En sistemas de archivos que no distinguen mayúsculas, renombrar
        // `nota.md` → `Nota.md` apunta al mismo archivo: se permite.
        let same_entry = from.as_str().eq_ignore_ascii_case(to.as_str());
        if full_to.exists() && !same_entry {
            return Err(StoreError::AlreadyExists(to.clone()));
        }
        fs::rename(&full_from, &full_to).map_err(io_err(&full_from))
    }

    fn ensure_folder(&self, path: &VaultPath) -> Result<(), StoreError> {
        if self.full(path).is_dir() {
            Ok(())
        } else {
            Err(StoreError::NotFound(path.clone()))
        }
    }

    fn create_empty_file(&self, path: &VaultPath) -> Result<(), StoreError> {
        let full = self.full(path);
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&full)
            .map(drop)
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::AlreadyExists => StoreError::AlreadyExists(path.clone()),
                _ => io_err(&full)(e),
            })
    }
}

/// Escritura atómica: temporal oculto en la misma carpeta + fsync + rename.
pub fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let dir = target.parent().ok_or_else(|| StoreError::Io {
        path: target.to_path_buf(),
        source: std::io::Error::other("ruta sin carpeta contenedora"),
    })?;
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let temp = dir.join(format!(
        ".{name}.rn-tmp-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(io_err(&temp))?;
        file.write_all(bytes).map_err(io_err(&temp))?;
        file.sync_all().map_err(io_err(&temp))?;
        drop(file);
        fs::rename(&temp, target).map_err(io_err(target))?;
        // Persistir la entrada de directorio (best effort; no existe en Windows).
        #[cfg(unix)]
        if let Ok(d) = fs::File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, NoteStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = NoteStore::new(dir.path());
        (dir, store)
    }

    fn p(s: &str) -> VaultPath {
        VaultPath::parse(s).unwrap()
    }

    #[test]
    fn decode_encode_roundtrip_preserves_format() {
        let raw = b"\xEF\xBB\xBF# T\r\nl\xC3\xADnea\r\n";
        let (text, format) = decode(&p("a.md"), raw).unwrap();
        assert_eq!(text, "# T\nlínea\n");
        assert!(format.bom);
        assert_eq!(format.line_ending, LineEnding::CrLf);
        assert_eq!(encode(&text, format), raw);
        assert!(matches!(
            decode(&p("a.md"), &[0xff, 0xfe]),
            Err(StoreError::NotUtf8(_))
        ));
    }

    #[test]
    fn save_detects_external_changes() {
        let (dir, store) = store();
        let path = store.create_note(&VaultPath::root(), Some("Nota")).unwrap();
        assert_eq!(path.as_str(), "Nota.md");
        let loaded = store.read(&path).unwrap();
        let fp = store
            .save(
                &path,
                "v1",
                loaded.format,
                SaveMode::IfUnchanged(loaded.fingerprint),
            )
            .unwrap();
        // Cambio externo.
        fs::write(dir.path().join("Nota.md"), "externo").unwrap();
        let err = store.save(&path, "v2", loaded.format, SaveMode::IfUnchanged(fp));
        assert!(matches!(err, Err(StoreError::Conflict(_))));
        assert_eq!(
            fs::read_to_string(dir.path().join("Nota.md")).unwrap(),
            "externo"
        );
        store
            .save(&path, "v2", loaded.format, SaveMode::Overwrite)
            .unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("Nota.md")).unwrap(),
            "v2"
        );
        // No quedan temporales.
        let leftovers = fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(leftovers, 1);
    }

    #[test]
    fn check_reports_modified_and_deleted() {
        let (dir, store) = store();
        let path = store.create_note(&VaultPath::root(), Some("a")).unwrap();
        let fp = store.read(&path).unwrap().fingerprint;
        assert!(matches!(
            store.check(&path, &fp).unwrap(),
            DiskCheck::Unchanged
        ));
        fs::write(dir.path().join("a.md"), "nuevo").unwrap();
        match store.check(&path, &fp).unwrap() {
            DiskCheck::Modified(l) => assert_eq!(l.text, "nuevo"),
            other => panic!("{other:?}"),
        }
        fs::remove_file(dir.path().join("a.md")).unwrap();
        assert!(matches!(
            store.check(&path, &fp).unwrap(),
            DiskCheck::Deleted
        ));
    }

    #[test]
    fn create_note_generates_unique_names() {
        let (_dir, store) = store();
        let a = store.create_note(&VaultPath::root(), None).unwrap();
        let b = store.create_note(&VaultPath::root(), None).unwrap();
        assert_eq!(a.as_str(), "Sin título.md");
        assert_eq!(b.as_str(), "Sin título 1.md");
        assert!(matches!(
            store.create_note(&VaultPath::root(), Some("Sin título")),
            Err(StoreError::AlreadyExists(_))
        ));
        assert!(matches!(
            store.create_note(&p("nope"), None),
            Err(StoreError::NotFound(_))
        ));
    }

    #[test]
    fn rename_keeps_note_extension_and_refuses_collisions() {
        let (_dir, store) = store();
        let a = store.create_note(&VaultPath::root(), Some("a")).unwrap();
        store.create_note(&VaultPath::root(), Some("b")).unwrap();
        assert!(matches!(
            store.rename(&a, "b"),
            Err(StoreError::AlreadyExists(_))
        ));
        let c = store.rename(&a, "c").unwrap();
        assert_eq!(c.as_str(), "c.md");
        // Cambio solo de mayúsculas permitido.
        let upper = store.rename(&c, "C").unwrap();
        assert_eq!(upper.as_str(), "C.md");
        assert!(store.rename(&upper, "x/y").is_err());
    }

    #[test]
    fn move_refuses_moving_folder_into_itself() {
        let (_dir, store) = store();
        let f = store.create_folder(&VaultPath::root(), "F").unwrap();
        let sub = store.create_folder(&f, "Sub").unwrap();
        assert!(matches!(
            store.move_to(&f, &sub),
            Err(StoreError::InvalidMove(_))
        ));
        assert!(matches!(
            store.move_to(&f, &f),
            Err(StoreError::InvalidMove(_))
        ));
        let n = store.create_note(&VaultPath::root(), Some("n")).unwrap();
        let moved = store.move_to(&n, &sub).unwrap();
        assert_eq!(moved.as_str(), "F/Sub/n.md");
        let back = store.move_to(&moved, &VaultPath::root()).unwrap();
        assert_eq!(back.as_str(), "n.md");
    }

    #[test]
    fn import_copies_with_free_name_and_links_inside_vault() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let store = NoteStore::new(dir.path());
        let src = outside.path().join("foto.png");
        fs::write(&src, b"png").unwrap();
        let first = store.import(&src, &p("img")).unwrap();
        let second = store.import(&src, &p("img")).unwrap();
        assert_eq!(
            (first.as_str(), second.as_str()),
            ("img/foto.png", "img/foto 1.png")
        );
        assert_eq!(fs::read(dir.path().join("img/foto 1.png")).unwrap(), b"png");
        // Ya en el vault: no se duplica.
        let again = store
            .import(&dir.path().join("img/foto.png"), &p("otra"))
            .unwrap();
        assert_eq!(again, first);
        assert!(!dir.path().join("otra").exists());
        assert!(
            store.import(outside.path(), &p("")).is_err(),
            "una carpeta no se importa"
        );
    }

    #[test]
    fn backup_copies_previous_version_with_limits() {
        let dir = tempfile::tempdir().unwrap();
        let store = NoteStore::new(dir.path());
        let n = p("a/n.md");
        assert_eq!(store.backup(&n).unwrap(), None, "sin archivo no hay copia");
        fs::create_dir_all(dir.path().join("a")).unwrap();
        fs::write(dir.path().join("a/n.md"), "v1").unwrap();
        let first = store.backup(&n).unwrap().unwrap();
        assert_eq!(fs::read_to_string(&first).unwrap(), "v1");
        assert_eq!(store.backup(&n).unwrap(), None, "una copia por intervalo");
        // Copias antiguas: se crea una nueva y se recortan a BACKUP_KEEP.
        let backups = first.parent().unwrap();
        fs::remove_file(&first).unwrap();
        for i in 0..BACKUP_KEEP {
            fs::write(backups.join(format!("{i}.md")), "viejo").unwrap();
        }
        assert!(store.backup(&n).unwrap().is_some());
        assert_eq!(fs::read_dir(backups).unwrap().count(), BACKUP_KEEP);
        assert!(!backups.join("0.md").exists());
        // Listado de la más reciente a la más antigua, y lectura.
        let list = store.backups(&n);
        assert_eq!(list.len(), BACKUP_KEEP);
        assert!(list.windows(2).all(|w| w[0].0 > w[1].0));
        assert_eq!(store.read_backup(&n, list[0].0).unwrap(), "v1");
        assert_eq!(store.read_backup(&n, 1).unwrap(), "viejo");
        assert!(store.read_backup(&n, 999).is_err());
        assert!(store.backups(&p("otra.md")).is_empty());
    }

    #[test]
    fn delete_moves_to_trash() {
        let (dir, store) = store();
        let f = store.create_folder(&VaultPath::root(), "F").unwrap();
        let n = store.create_note(&f, Some("n")).unwrap();
        let trashed = store.delete(&f).unwrap();
        assert!(!dir.path().join("F").exists());
        assert!(trashed.join("n.md").is_file());
        assert!(trashed.starts_with(dir.path().join(".rust-notes/trash")));
        assert!(matches!(store.delete(&n), Err(StoreError::NotFound(_))));
        assert!(store.delete(&VaultPath::root()).is_err());
    }

    #[test]
    fn create_note_at_makes_missing_folders() {
        let dir = tempfile::tempdir().unwrap();
        let store = NoteStore::new(dir.path());
        let p = |s: &str| VaultPath::parse(s).unwrap();
        assert_eq!(
            store.create_note_at(&p("A/B/Idea")).unwrap(),
            p("A/B/Idea.md")
        );
        assert!(dir.path().join("A/B/Idea.md").is_file());
        assert_eq!(store.create_note_at(&p("x.md")).unwrap(), p("x.md"));
        assert!(matches!(
            store.create_note_at(&p("x.md")),
            Err(StoreError::AlreadyExists(_))
        ));
    }

    #[test]
    fn name_validation() {
        for bad in [
            "", " a", "a ", ".oculto", "a.", "a/b", "a:b", "CON", "com1.md", "a\nb",
        ] {
            assert!(validate_name(bad).is_err(), "{bad:?} debería ser inválido");
        }
        for good in ["Ideas", "Proyecto A.md", "año 2026", "console", "COM10"] {
            assert!(validate_name(good).is_ok(), "{good:?} debería ser válido");
        }
    }
}
