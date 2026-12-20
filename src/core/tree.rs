//! Modelo inmutable del árbol de archivos del vault.
//!
//! Se construye completo en un hilo de fondo ([`FileTree::scan`]) y se entrega a
//! la UI ya ordenado, de modo que pintar el explorador no toca el disco.
//! Los enlaces simbólicos no se siguen: evita ciclos y que el vault "escape" de
//! su carpeta.

use std::path::Path;
use std::time::SystemTime;

use super::vault::{is_hidden_name, is_note_name};
use super::{VaultError, VaultPath};

/// Profundidad máxima de recorrido; protege ante estructuras patológicas.
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Folder,
    Note,
    /// Cualquier otro archivo: imágenes, PDF, adjuntos…
    Attachment,
}

#[derive(Debug, Clone)]
pub struct TreeNode {
    pub path: VaultPath,
    pub name: String,
    pub kind: EntryKind,
    /// Tamaño en bytes (archivos) o suma recursiva (carpetas).
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// Ordenados: carpetas primero, después por nombre sin distinguir mayúsculas.
    pub children: Vec<TreeNode>,
}

impl TreeNode {
    pub fn is_folder(&self) -> bool {
        self.kind == EntryKind::Folder
    }

    /// Nombre a mostrar: las notas se muestran sin extensión, como títulos.
    pub fn display_name(&self) -> &str {
        match self.kind {
            EntryKind::Note => self.path.file_stem(),
            _ => &self.name,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TreeStats {
    pub notes: usize,
    pub folders: usize,
    pub attachments: usize,
    pub total_bytes: u64,
    /// Carpetas que no se pudieron leer (permisos, etc.). No abortan el escaneo.
    pub unreadable: usize,
}

#[derive(Debug, Clone)]
pub struct FileTree {
    pub root: TreeNode,
    pub stats: TreeStats,
}

impl FileTree {
    /// Recorre `root` y construye el árbol. Solo falla si la raíz es ilegible;
    /// los errores en subcarpetas se contabilizan en [`TreeStats::unreadable`].
    pub fn scan(root: &Path) -> Result<Self, VaultError> {
        let metadata = std::fs::metadata(root).map_err(|e| VaultError::io(root, e))?;
        if !metadata.is_dir() {
            return Err(VaultError::NotADirectory(root.to_path_buf()));
        }
        let mut stats = TreeStats::default();
        let entries = std::fs::read_dir(root).map_err(|e| VaultError::io(root, e))?;
        let children = scan_entries(entries, &VaultPath::root(), 0, &mut stats);
        let size = children.iter().map(|c| c.size).sum();
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(Self {
            root: TreeNode {
                path: VaultPath::root(),
                name,
                kind: EntryKind::Folder,
                size,
                modified: metadata.modified().ok(),
                children,
            },
            stats,
        })
    }

    /// Busca un nodo por ruta descendiendo componente a componente.
    pub fn find(&self, path: &VaultPath) -> Option<&TreeNode> {
        let mut node = &self.root;
        for part in path.components() {
            node = node.children.iter().find(|c| c.name == part)?;
        }
        Some(node)
    }

    /// Filas visibles del explorador en orden de pintado: `(profundidad, nodo)`.
    /// Solo desciende en las carpetas para las que `is_expanded` es cierto, así
    /// el coste es proporcional a lo que se ve, no al tamaño del vault.
    pub fn visible_rows(
        &self,
        is_expanded: impl Fn(&VaultPath) -> bool,
    ) -> Vec<(usize, &TreeNode)> {
        fn walk<'a>(
            node: &'a TreeNode,
            depth: usize,
            is_expanded: &dyn Fn(&VaultPath) -> bool,
            out: &mut Vec<(usize, &'a TreeNode)>,
        ) {
            for child in &node.children {
                out.push((depth, child));
                if child.is_folder() && is_expanded(&child.path) {
                    walk(child, depth + 1, is_expanded, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root, 0, &is_expanded, &mut out);
        out
    }

    /// Todas las notas del vault en orden de árbol.
    /// Todas las notas del vault, en orden del árbol.
    pub fn notes(&self) -> Vec<&TreeNode> {
        self.files().filter(|n| n.kind == EntryKind::Note).collect()
    }

    /// Todos los archivos (notas y adjuntos), en orden del árbol.
    pub fn files(&self) -> impl Iterator<Item = &TreeNode> {
        fn walk<'a>(node: &'a TreeNode, out: &mut Vec<&'a TreeNode>) {
            for child in &node.children {
                match child.kind {
                    EntryKind::Folder => walk(child, out),
                    EntryKind::Note | EntryKind::Attachment => out.push(child),
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        out.into_iter()
    }

    pub fn folder_paths(&self) -> Vec<VaultPath> {
        fn walk(node: &TreeNode, out: &mut Vec<VaultPath>) {
            for child in node.children.iter().filter(|c| c.is_folder()) {
                out.push(child.path.clone());
                walk(child, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        out
    }
}

fn scan_entries(
    entries: std::fs::ReadDir,
    parent: &VaultPath,
    depth: usize,
    stats: &mut TreeStats,
) -> Vec<TreeNode> {
    let mut nodes = Vec::new();
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            tracing::warn!(path = %entry.path().display(), "nombre no UTF-8 ignorado");
            continue;
        };
        if is_hidden_name(&name) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let Ok(path) = parent.join(&name) else {
            continue;
        };
        let metadata = entry.metadata().ok();
        let modified = metadata.as_ref().and_then(|m| m.modified().ok());

        if file_type.is_dir() {
            stats.folders += 1;
            let children = if depth + 1 >= MAX_DEPTH {
                Vec::new()
            } else {
                match std::fs::read_dir(entry.path()) {
                    Ok(sub) => scan_entries(sub, &path, depth + 1, stats),
                    Err(err) => {
                        stats.unreadable += 1;
                        tracing::warn!(path = %entry.path().display(), %err, "carpeta ilegible");
                        Vec::new()
                    }
                }
            };
            let size = children.iter().map(|c| c.size).sum();
            nodes.push(TreeNode {
                path,
                name,
                kind: EntryKind::Folder,
                size,
                modified,
                children,
            });
        } else if file_type.is_file() {
            let size = metadata.as_ref().map_or(0, |m| m.len());
            let kind = if is_note_name(&name) {
                stats.notes += 1;
                EntryKind::Note
            } else {
                stats.attachments += 1;
                EntryKind::Attachment
            };
            stats.total_bytes += size;
            nodes.push(TreeNode {
                path,
                name,
                kind,
                size,
                modified,
                children: Vec::new(),
            });
        }
    }
    nodes.sort_by(|a, b| {
        b.is_folder()
            .cmp(&a.is_folder())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        fs::create_dir_all(r.join("Proyectos")).unwrap();
        fs::create_dir_all(r.join("Recursos")).unwrap();
        fs::create_dir_all(r.join(".rust-notes")).unwrap();
        fs::write(r.join("Inicio.md"), "# Inicio").unwrap();
        fs::write(r.join("zeta.md"), "z").unwrap();
        fs::write(r.join("Proyectos/Proyecto B.md"), "b").unwrap();
        fs::write(r.join("Proyectos/proyecto a.md"), "a").unwrap();
        fs::write(r.join("Recursos/imagen.png"), [0u8; 10]).unwrap();
        fs::write(r.join(".rust-notes/config.toml"), "").unwrap();
        dir
    }

    #[test]
    fn scan_orders_and_counts() {
        let dir = fixture();
        let tree = FileTree::scan(dir.path()).unwrap();
        let names: Vec<_> = tree.root.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Proyectos", "Recursos", "Inicio.md", "zeta.md"]);
        let proj = tree.find(&VaultPath::parse("Proyectos").unwrap()).unwrap();
        let names: Vec<_> = proj.children.iter().map(|c| c.display_name()).collect();
        assert_eq!(names, ["proyecto a", "Proyecto B"]);
        assert_eq!(tree.stats.notes, 4);
        assert_eq!(tree.stats.folders, 2, "las carpetas ocultas no cuentan");
        assert_eq!(tree.stats.attachments, 1);
        assert_eq!(
            tree.find(&VaultPath::parse("Recursos").unwrap())
                .unwrap()
                .size,
            10
        );
    }

    #[test]
    fn find_missing_returns_none() {
        let dir = fixture();
        let tree = FileTree::scan(dir.path()).unwrap();
        assert!(tree.find(&VaultPath::parse("nope/x.md").unwrap()).is_none());
        assert!(
            tree.find(&VaultPath::parse(".rust-notes").unwrap())
                .is_none()
        );
        assert_eq!(tree.folder_paths().len(), 2);
        assert_eq!(tree.notes().len(), 4);
    }

    #[test]
    fn visible_rows_follow_expansion() {
        let dir = fixture();
        let tree = FileTree::scan(dir.path()).unwrap();
        assert_eq!(tree.visible_rows(|_| false).len(), 4);
        let proj = VaultPath::parse("Proyectos").unwrap();
        let rows = tree.visible_rows(|p| *p == proj);
        let flat: Vec<_> = rows.iter().map(|(d, n)| (*d, n.name.as_str())).collect();
        assert_eq!(
            flat,
            [
                (0, "Proyectos"),
                (1, "proyecto a.md"),
                (1, "Proyecto B.md"),
                (0, "Recursos"),
                (0, "Inicio.md"),
                (0, "zeta.md"),
            ]
        );
    }

    #[test]
    fn scan_fails_on_missing_root() {
        let dir = tempfile::tempdir().unwrap();
        assert!(FileTree::scan(&dir.path().join("missing")).is_err());
    }
}
