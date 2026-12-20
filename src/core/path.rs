//! [`VaultPath`]: ruta relativa al vault, validada y normalizada.
//!
//! Es el único tipo de ruta que circula por la aplicación por encima de la capa
//! de sistema de archivos. Al construirse rechaza rutas absolutas y componentes
//! `..`, de modo que convertirla en una ruta real con [`VaultPath::to_fs`]
//! nunca puede escapar de la raíz del vault (protección contra *path traversal*).

use std::fmt;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::PathError;

/// Ruta relativa a la raíz del vault con separadores `/`.
/// La cadena vacía representa la raíz.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct VaultPath(String);

impl VaultPath {
    /// Raíz del vault.
    pub fn root() -> Self {
        Self(String::new())
    }

    /// Valida una ruta escrita por el usuario o leída de configuración.
    /// Acepta `/` y `\` como separadores; ignora componentes vacíos y `.`.
    pub fn parse(raw: &str) -> Result<Self, PathError> {
        if raw.contains('\0') {
            return Err(PathError::InvalidCharacter(raw.to_owned()));
        }
        if raw.starts_with('/') || raw.starts_with('\\') || looks_like_drive(raw) {
            return Err(PathError::Absolute(raw.to_owned()));
        }
        let mut parts = Vec::new();
        for part in raw.split(['/', '\\']) {
            match part {
                "" | "." => {}
                ".." => return Err(PathError::Traversal(raw.to_owned())),
                p => parts.push(p),
            }
        }
        Ok(Self(parts.join("/")))
    }

    /// Construye la ruta relativa de `full`, que debe estar dentro de `root`.
    pub fn from_fs(root: &Path, full: &Path) -> Result<Self, PathError> {
        let rel = full
            .strip_prefix(root)
            .map_err(|_| PathError::OutsideVault(full.display().to_string()))?;
        let mut parts = Vec::new();
        for component in rel.components() {
            match component {
                Component::Normal(os) => parts.push(
                    os.to_str()
                        .ok_or_else(|| PathError::InvalidCharacter(full.display().to_string()))?
                        .to_owned(),
                ),
                Component::CurDir => {}
                _ => return Err(PathError::Traversal(full.display().to_string())),
            }
        }
        Ok(Self(parts.join("/")))
    }

    /// Añade un único componente (nombre de archivo o carpeta).
    pub fn join(&self, name: &str) -> Result<Self, PathError> {
        let invalid =
            name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']);
        if invalid {
            return Err(PathError::InvalidName(name.to_owned()));
        }
        Ok(if self.is_root() {
            Self(name.to_owned())
        } else {
            Self(format!("{}/{}", self.0, name))
        })
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    /// Último componente; cadena vacía para la raíz.
    pub fn file_name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or("")
    }

    /// Nombre sin extensión (`Ideas.md` → `Ideas`).
    pub fn file_stem(&self) -> &str {
        let name = self.file_name();
        match name.rfind('.') {
            Some(0) | None => name,
            Some(i) => &name[..i],
        }
    }

    /// Extensión en minúsculas, si existe.
    pub fn extension(&self) -> Option<String> {
        let name = self.file_name();
        match name.rfind('.') {
            Some(0) | None => None,
            Some(i) => Some(name[i + 1..].to_ascii_lowercase()),
        }
    }

    pub fn parent(&self) -> Option<Self> {
        if self.is_root() {
            return None;
        }
        Some(match self.0.rfind('/') {
            Some(i) => Self(self.0[..i].to_owned()),
            None => Self::root(),
        })
    }

    /// Todas las carpetas que contienen esta ruta, de la más externa a la más
    /// interna, sin incluir la raíz ni la propia ruta.
    pub fn ancestors(&self) -> Vec<Self> {
        let mut out = Vec::new();
        let mut current = self.parent();
        while let Some(p) = current {
            if p.is_root() {
                break;
            }
            current = p.parent();
            out.push(p);
        }
        out.reverse();
        out
    }

    pub fn components(&self) -> impl Iterator<Item = &str> {
        self.0.split('/').filter(|s| !s.is_empty())
    }

    /// Ruta real en disco. Segura por construcción: no contiene `..` ni es absoluta.
    pub fn to_fs(&self, root: &Path) -> PathBuf {
        let mut path = root.to_path_buf();
        path.extend(self.components());
        path
    }
}

impl fmt::Display for VaultPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_root() {
            f.write_str("/")
        } else {
            f.write_str(&self.0)
        }
    }
}

impl TryFrom<String> for VaultPath {
    type Error = PathError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<VaultPath> for String {
    fn from(value: VaultPath) -> Self {
        value.0
    }
}

/// ¿`path` es `base` o está dentro de la carpeta `base`?
pub fn is_within(path: &VaultPath, base: &VaultPath) -> bool {
    path == base || path.as_str().starts_with(&format!("{}/", base.as_str()))
}

/// Si `path` está dentro de `from`, devuelve la ruta equivalente bajo `to`.
pub fn rebase(path: &VaultPath, from: &VaultPath, to: &VaultPath) -> Option<VaultPath> {
    if path == from {
        return Some(to.clone());
    }
    let rest = path.as_str().strip_prefix(&format!("{}/", from.as_str()))?;
    VaultPath::parse(&format!("{}/{rest}", to.as_str())).ok()
}

/// `C:` / `c:\...` en Windows se trata como ruta absoluta en cualquier plataforma.
fn looks_like_drive(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_normalizes_separators() {
        let p = VaultPath::parse("Proyectos\\Rust//./Notas.md").unwrap();
        assert_eq!(p.as_str(), "Proyectos/Rust/Notas.md");
    }

    #[test]
    fn parse_rejects_traversal_and_absolute() {
        assert!(matches!(
            VaultPath::parse("a/../b"),
            Err(PathError::Traversal(_))
        ));
        assert!(matches!(
            VaultPath::parse("/etc/passwd"),
            Err(PathError::Absolute(_))
        ));
        assert!(matches!(
            VaultPath::parse("C:\\x"),
            Err(PathError::Absolute(_))
        ));
        assert!(VaultPath::parse("a\0b").is_err());
    }

    #[test]
    fn join_rejects_separators() {
        let root = VaultPath::root();
        assert!(root.join("../x").is_err());
        assert!(root.join("a/b").is_err());
        assert!(root.join("").is_err());
        assert_eq!(root.join("Inicio.md").unwrap().as_str(), "Inicio.md");
    }

    #[test]
    fn name_parts() {
        let p = VaultPath::parse("Personal/Ideas.MD").unwrap();
        assert_eq!(p.file_name(), "Ideas.MD");
        assert_eq!(p.file_stem(), "Ideas");
        assert_eq!(p.extension().as_deref(), Some("md"));
        assert_eq!(p.parent().unwrap().as_str(), "Personal");
        assert_eq!(VaultPath::parse(".hidden").unwrap().extension(), None);
    }

    #[test]
    fn ancestors_exclude_root_and_self() {
        let p = VaultPath::parse("a/b/c.md").unwrap();
        let anc: Vec<_> = p
            .ancestors()
            .iter()
            .map(|a| a.as_str().to_owned())
            .collect();
        assert_eq!(anc, vec!["a", "a/b"]);
    }

    #[test]
    fn from_fs_requires_prefix() {
        let root = Path::new("/vault");
        let ok = VaultPath::from_fs(root, Path::new("/vault/x/y.md")).unwrap();
        assert_eq!(ok.as_str(), "x/y.md");
        assert!(VaultPath::from_fs(root, Path::new("/other/y.md")).is_err());
    }

    #[test]
    fn deserialization_validates() {
        assert!(VaultPath::try_from("../x".to_owned()).is_err());
        let p = VaultPath::try_from("a/b.md".to_owned()).unwrap();
        assert_eq!(String::from(p), "a/b.md");
    }
}
