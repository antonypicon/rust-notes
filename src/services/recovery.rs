//! Recuperación tras un cierre inesperado: mientras un documento tiene
//! cambios sin guardar, su texto se copia periódicamente a
//! `<datos>/recovery/<hash del vault>/<hash de la ruta>.md`. La primera línea
//! del archivo es la ruta de la nota dentro del vault.
//!
//! El archivo se borra al quedar el documento limpio o cerrarse, y la carpeta
//! entera al cerrar el vault de forma ordenada. Lo que quede al abrir el
//! vault es de una sesión que terminó mal: se ofrece recuperarlo.

use std::path::{Path, PathBuf};

use ropey::Rope;

use crate::core::VaultPath;
use crate::core::store::{StoreError, write_atomic};

#[derive(Debug, Clone)]
pub struct RecoveryDir {
    dir: PathBuf,
}

/// FNV-1a de 64 bits: estable entre versiones (a diferencia de `DefaultHasher`),
/// así los borradores siguen encontrándose tras actualizar la aplicación.
fn stable_hash(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    format!("{hash:016x}")
}

impl RecoveryDir {
    /// Carpeta de borradores del vault `root` dentro de `data_dir`.
    pub fn new(data_dir: &Path, root: &Path) -> Self {
        Self {
            dir: data_dir
                .join("recovery")
                .join(stable_hash(&root.to_string_lossy())),
        }
    }

    fn file(&self, path: &VaultPath) -> PathBuf {
        self.dir.join(format!("{}.md", stable_hash(path.as_str())))
    }

    pub fn write(&self, path: &VaultPath, text: &str) -> Result<(), StoreError> {
        std::fs::create_dir_all(&self.dir).map_err(|source| StoreError::Io {
            path: self.dir.clone(),
            source,
        })?;
        let content = format!("{path}\n{text}");
        write_atomic(&self.file(path), content.as_bytes())
    }

    /// Borra el borrador de `path` (no existir no es un error).
    pub fn remove(&self, path: &VaultPath) {
        let _ = std::fs::remove_file(self.file(path));
    }

    /// Borra todos los borradores del vault.
    pub fn clear(&self) {
        if let Err(err) = std::fs::remove_dir_all(&self.dir)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(%err, dir = %self.dir.display(), "no se pudieron borrar los borradores");
        }
    }

    /// Escribe y borra borradores en un hilo aparte (escribir hace `fsync`).
    // shortcut: un hilo por lote sin orden entre lotes; basta con lotes cada
    // 5 s, pasar a un hilo único con cola si alguna vez se lanzan más seguidos.
    pub fn sync_in_background(&self, writes: Vec<(VaultPath, Rope)>, removes: Vec<VaultPath>) {
        let this = self.clone();
        let spawned = std::thread::Builder::new()
            .name("recovery".into())
            .spawn(move || {
                for path in &removes {
                    this.remove(path);
                }
                for (path, text) in writes {
                    if let Err(err) = this.write(&path, &text.to_string()) {
                        tracing::warn!(%err, "no se pudo escribir el borrador de recuperación");
                    }
                }
            });
        if let Err(err) = spawned {
            tracing::error!(%err, "no se pudo crear el hilo de recuperación");
        }
    }

    /// Borradores que quedaron de una sesión anterior, ordenados por ruta.
    /// Los ilegibles o con una ruta inválida se ignoran.
    pub fn list(&self) -> Vec<(VaultPath, String)> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut drafts: Vec<_> = entries
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
            .filter_map(|e| std::fs::read_to_string(e.path()).ok())
            .filter_map(|content| {
                let (first, text) = content.split_once('\n')?;
                Some((VaultPath::parse(first).ok()?, text.to_string()))
            })
            .collect();
        drafts.sort_by(|a, b| a.0.cmp(&b.0));
        drafts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drafts_round_trip() {
        let data = tempfile::tempdir().unwrap();
        let rec = RecoveryDir::new(data.path(), Path::new("/vaults/uno"));
        let other = RecoveryDir::new(data.path(), Path::new("/vaults/dos"));
        let a = VaultPath::parse("a.md").unwrap();
        let b = VaultPath::parse("dir/b.md").unwrap();
        rec.write(&a, "hola\nmundo").unwrap();
        rec.write(&b, "").unwrap();
        rec.write(&a, "nuevo").unwrap();
        assert_eq!(
            rec.list(),
            vec![(a.clone(), "nuevo".to_string()), (b.clone(), String::new())]
        );
        assert!(other.list().is_empty(), "cada vault tiene su carpeta");
        rec.remove(&a);
        assert_eq!(rec.list().len(), 1);
        rec.clear();
        assert!(rec.list().is_empty());
        assert_eq!(stable_hash("a.md"), stable_hash("a.md"));
    }
}
