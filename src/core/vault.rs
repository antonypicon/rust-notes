//! Un [`Vault`] es una carpeta normal del sistema de archivos. Los archivos
//! Markdown son la fuente de verdad; la carpeta oculta `.rust-notes/` guardará
//! únicamente datos derivados (índices, caché SQLite, configuración local).

use std::path::{Path, PathBuf};

use super::{VaultError, VaultPath};

/// Carpeta de metadatos auxiliares dentro de cada vault.
pub const META_DIR: &str = ".rust-notes";

/// Extensiones que se tratan como notas.
pub const NOTE_EXTENSIONS: &[&str] = &["md", "markdown"];

/// Vault abierto. Inmutable: guarda la raíz canónica y su nombre visible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vault {
    root: PathBuf,
    name: String,
}

impl Vault {
    /// Abre una carpeta existente como vault. No escribe nada en disco: la
    /// carpeta `.rust-notes/` se creará solo cuando haga falta persistir algo.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, VaultError> {
        let path = path.as_ref();
        let root = path.canonicalize().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => VaultError::NotFound(path.to_path_buf()),
            _ => VaultError::io(path, e),
        })?;
        if !root.is_dir() {
            return Err(VaultError::NotADirectory(root));
        }
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.display().to_string());
        Ok(Self { root, name })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn meta_dir(&self) -> PathBuf {
        self.root.join(META_DIR)
    }

    /// Ruta absoluta de una entrada del vault.
    pub fn resolve(&self, path: &VaultPath) -> PathBuf {
        path.to_fs(&self.root)
    }

    /// Convierte una ruta absoluta en [`VaultPath`], fallando si está fuera.
    pub fn relativize(&self, full: &Path) -> Result<VaultPath, VaultError> {
        Ok(VaultPath::from_fs(&self.root, full)?)
    }
}

/// ¿Debe tratarse este nombre de archivo como nota Markdown?
pub fn is_note_name(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty() && NOTE_EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext))
    })
}

/// Formatos de imagen que la aplicación sabe decodificar y mostrar.
pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];

pub fn is_image_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| IMAGE_EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)))
}

/// Entradas ocultas (`.git`, `.rust-notes`, `.DS_Store`…) no se muestran.
pub fn is_hidden_name(name: &str) -> bool {
    name.starts_with('.')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_rejects_missing_and_files() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            Vault::open(dir.path().join("nope")),
            Err(VaultError::NotFound(_))
        ));
        let file = dir.path().join("f.md");
        std::fs::write(&file, "x").unwrap();
        assert!(matches!(
            Vault::open(&file),
            Err(VaultError::NotADirectory(_))
        ));
    }

    #[test]
    fn open_canonicalizes_and_names() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("MiVault");
        std::fs::create_dir(&sub).unwrap();
        let vault = Vault::open(sub.join("..").join("MiVault")).unwrap();
        assert_eq!(vault.name(), "MiVault");
        assert!(
            !vault.meta_dir().exists(),
            "abrir no debe escribir en disco"
        );
        let p = VaultPath::parse("a/b.md").unwrap();
        assert_eq!(vault.relativize(&vault.resolve(&p)).unwrap(), p);
    }

    #[test]
    fn note_detection() {
        assert!(is_note_name("Ideas.md"));
        assert!(is_note_name("X.Markdown"));
        assert!(!is_note_name(".md"));
        assert!(!is_note_name("img.png"));
        assert!(!is_note_name("md"));
    }
}
