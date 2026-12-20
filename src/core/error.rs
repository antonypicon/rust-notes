//! Errores del dominio. Se usan tipos concretos (`thiserror`) en las capas
//! inferiores; `anyhow` queda reservado para el borde de la aplicación (`main`).

use std::path::PathBuf;

/// Error al construir o validar una [`VaultPath`](super::VaultPath).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    #[error("la ruta «{0}» es absoluta; se esperaba una ruta relativa al vault")]
    Absolute(String),
    #[error("la ruta «{0}» intenta salir del vault («..»)")]
    Traversal(String),
    #[error("la ruta «{0}» contiene caracteres no permitidos")]
    InvalidCharacter(String),
    #[error("la ruta «{0}» no pertenece al vault")]
    OutsideVault(String),
    #[error("nombre de archivo vacío o inválido: «{0}»")]
    InvalidName(String),
}

/// Error al abrir o recorrer un vault.
#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("la carpeta «{}» no existe", .0.display())]
    NotFound(PathBuf),
    #[error("«{}» no es una carpeta", .0.display())]
    NotADirectory(PathBuf),
    #[error("error de E/S en «{}»: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(transparent)]
    Path(#[from] PathError),
}

impl VaultError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
