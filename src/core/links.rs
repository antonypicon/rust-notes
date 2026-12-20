//! Resolución de enlaces internos y rutas relativas de imágenes.
//!
//! Enlaces Markdown relativos (`[x](../Otra%20nota.md)`), imágenes locales y
//! wikilinks por nombre ([`LinkResolver`]). El índice de enlaces
//! (`core::graph`) y la actualización al renombrar (`core::refactor`) se
//! apoyan en estas mismas reglas.

use std::collections::{HashMap, HashSet};

use super::analysis::LinkKind;
use super::path::VaultPath;
use super::tree::FileTree;
use super::vault::is_note_name;

/// Resultado de resolver un wikilink por nombre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    Unique(VaultPath),
    /// Varios candidatos con el mismo nombre, del más al menos cercano.
    Ambiguous(Vec<VaultPath>),
    Missing,
}

/// ¿Es un enlace externo (con esquema)?
pub fn is_external(target: &str) -> bool {
    let Some((scheme, _)) = target.split_once(':') else {
        return false;
    };
    // `C:` en rutas de Windows no es un esquema.
    scheme.len() > 1
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Decodifica `%XX` (UTF-8). Secuencias inválidas se dejan tal cual.
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = s.get(i + 1..i + 3)
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_owned())
}

/// Quita el ancla (`#sección`) y la consulta (`?x`) de un destino.
pub fn strip_fragment(target: &str) -> &str {
    let end = target.find(['#', '?']).unwrap_or(target.len());
    &target[..end]
}

/// Resuelve `target` relativo a la carpeta de `from` (o a la raíz del vault
/// si empieza por `/`). `None` si sale del vault o no es una ruta válida.
pub fn resolve_relative(from: &VaultPath, target: &str) -> Option<VaultPath> {
    let target = percent_decode(strip_fragment(target.trim()));
    if target.is_empty() || is_external(&target) {
        return None;
    }
    let (base, rest) = match target.strip_prefix('/') {
        Some(rest) => (Vec::new(), rest.to_owned()),
        None => (
            from.parent()
                .map(|p| p.components().map(str::to_owned).collect())
                .unwrap_or_default(),
            target,
        ),
    };
    let mut parts: Vec<String> = base;
    for part in rest.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p.to_owned()),
        }
    }
    VaultPath::parse(&parts.join("/"))
        .ok()
        .filter(|p| !p.is_root())
}

/// Separa `Nota#Sección|alias` en (nota, sección).
pub fn split_wikilink(target: &str) -> (&str, Option<&str>) {
    let target = target.split('|').next().unwrap_or(target).trim();
    match target.split_once('#') {
        Some((name, heading)) => (name.trim(), Some(heading.trim())),
        None => (target, None),
    }
}

/// Índice de nombres del vault para resolver enlaces sin recorrer el árbol
/// en cada consulta. Se construye una vez por escaneo (coste lineal).
///
/// Reglas (como Obsidian): un wikilink con carpetas (`[[A/Nota]]`) se
/// compara con la ruta; uno sin carpetas, con el nombre del archivo (sin
/// extensión para las notas, completo para adjuntos). Sin distinguir
/// mayúsculas. Con varios candidatos, se ordenan por cercanía a la carpeta
/// de la nota que enlaza: misma carpeta primero y luego menor profundidad.
#[derive(Debug, Clone, Default)]
pub struct LinkResolver {
    files: HashSet<VaultPath>,
    by_name: HashMap<String, Vec<VaultPath>>,
    by_path: HashMap<String, Vec<VaultPath>>,
}

impl LinkResolver {
    pub fn new(paths: impl IntoIterator<Item = VaultPath>) -> Self {
        let mut resolver = Self::default();
        for path in paths {
            resolver.insert(path);
        }
        resolver
    }

    pub fn from_tree(tree: &FileTree) -> Self {
        Self::new(tree.files().map(|n| n.path.clone()))
    }

    fn insert(&mut self, path: VaultPath) {
        if path.is_root() || !self.files.insert(path.clone()) {
            return;
        }
        let add = |map: &mut HashMap<String, Vec<VaultPath>>, key: String| {
            let list = map.entry(key).or_default();
            if !list.contains(&path) {
                list.push(path.clone());
            }
        };
        let lower = path.as_str().to_lowercase();
        add(&mut self.by_path, lower.clone());
        add(&mut self.by_name, path.file_name().to_lowercase());
        if is_note_name(path.file_name()) {
            let stem_len = lower.len() - path.file_name().len() + path.file_stem().len();
            add(&mut self.by_path, lower[..stem_len].to_owned());
            add(&mut self.by_name, path.file_stem().to_lowercase());
        }
    }

    pub fn contains(&self, path: &VaultPath) -> bool {
        self.files.contains(path)
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn paths(&self) -> impl Iterator<Item = &VaultPath> {
        self.files.iter()
    }

    /// Resuelve el nombre de un wikilink escrito en la nota `from`.
    pub fn resolve_name(&self, from: &VaultPath, name: &str) -> Resolution {
        let wanted = name.trim().trim_start_matches('/').to_lowercase();
        let wanted = wanted.strip_suffix(".md").unwrap_or(&wanted);
        if wanted.is_empty() {
            return Resolution::Missing;
        }
        let map = if wanted.contains('/') {
            &self.by_path
        } else {
            &self.by_name
        };
        let mut found = map.get(wanted).cloned().unwrap_or_default();
        match found.len() {
            0 => Resolution::Missing,
            1 => Resolution::Unique(found.remove(0)),
            _ => {
                let folder = from.parent();
                found.sort_by(|a, b| {
                    let key =
                        |p: &VaultPath| (p.parent() != folder, p.as_str().matches('/').count());
                    key(a).cmp(&key(b)).then_with(|| a.cmp(b))
                });
                Resolution::Ambiguous(found)
            }
        }
    }

    /// Resuelve un enlace de la nota `from` (wikilink o ruta relativa).
    pub fn resolve(&self, from: &VaultPath, kind: LinkKind, target: &str) -> Resolution {
        match kind {
            LinkKind::Wiki => self.resolve_name(from, target),
            LinkKind::Markdown => {
                let Some(path) = resolve_relative(from, target) else {
                    return Resolution::Missing;
                };
                if self.contains(&path) {
                    return Resolution::Unique(path);
                }
                // `[x](Otra nota)`: Obsidian admite omitir la extensión.
                match VaultPath::parse(&format!("{}.md", path.as_str())) {
                    Ok(with_ext) if self.contains(&with_ext) => Resolution::Unique(with_ext),
                    _ => Resolution::Missing,
                }
            }
        }
    }

    /// Nombre más corto con el que un wikilink escrito en `from` llega a
    /// `target`: el nombre del archivo si no es ambiguo desde ahí, si no
    /// la ruta completa (sin extensión en las notas).
    pub fn shortest_name(&self, from: &VaultPath, target: &VaultPath) -> String {
        let note = is_note_name(target.file_name());
        let name = if note {
            target.file_stem()
        } else {
            target.file_name()
        };
        if self.resolve_name(from, name) == Resolution::Unique(target.clone()) {
            return name.to_owned();
        }
        wiki_path(target)
    }
}

impl Resolution {
    /// Destino elegido: el único o el más cercano de los ambiguos.
    pub fn best(&self) -> Option<&VaultPath> {
        match self {
            Self::Unique(p) => Some(p),
            Self::Ambiguous(list) => list.first(),
            Self::Missing => None,
        }
    }
}

/// Ruta completa para un wikilink (sin `.md` en las notas).
pub fn wiki_path(target: &VaultPath) -> String {
    let path = target.as_str();
    match path.strip_suffix(".md") {
        Some(stem) if is_note_name(target.file_name()) => stem.to_owned(),
        _ => path.to_owned(),
    }
}

/// Ruta de `to` relativa a la carpeta de `from`, codificada para un enlace
/// Markdown (`../Otra%20carpeta/Nota.md`).
pub fn relative_link(from: &VaultPath, to: &VaultPath) -> String {
    let base: Vec<&str> = match from.parent() {
        Some(_) => {
            let mut parts: Vec<&str> = from.components().collect();
            parts.pop();
            parts
        }
        None => Vec::new(),
    };
    let target: Vec<&str> = to.components().collect();
    let common = base.iter().zip(&target).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = vec!["..".to_owned(); base.len() - common];
    parts.extend(target[common..].iter().map(|p| percent_encode(p)));
    parts.join("/")
}

/// Codifica lo que rompería un destino Markdown (espacios, paréntesis, `%`…).
pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            ' ' | '(' | ')' | '<' | '>' | '%' | '#' | '?' | '[' | ']' | '\\' => {
                out.push_str(&format!("%{:02X}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> VaultPath {
        VaultPath::parse(s).unwrap()
    }

    #[test]
    fn relative_paths() {
        let from = p("Proyectos/A.md");
        assert_eq!(resolve_relative(&from, "B.md"), Some(p("Proyectos/B.md")));
        assert_eq!(
            resolve_relative(&from, "../Recursos/img%20uno.png"),
            Some(p("Recursos/img uno.png"))
        );
        assert_eq!(
            resolve_relative(&from, "/Inicio.md#arriba"),
            Some(p("Inicio.md"))
        );
        assert_eq!(
            resolve_relative(&from, "../../fuera.md"),
            None,
            "no sale del vault"
        );
        assert_eq!(resolve_relative(&from, "https://x.org"), None);
        assert_eq!(
            resolve_relative(&from, "./"),
            Some(p("Proyectos")),
            "carpeta"
        );
        assert_eq!(
            resolve_relative(&p("A.md"), "./"),
            None,
            "la raíz no es un destino"
        );
    }

    #[test]
    fn schemes_and_wikilink_parts() {
        assert!(is_external("https://x.org"));
        assert!(is_external("mailto:a@b.c"));
        assert!(!is_external("C:/notas/a.md"));
        assert!(!is_external("nota.md"));
        assert_eq!(split_wikilink("Nota#Intro|ver"), ("Nota", Some("Intro")));
        assert_eq!(split_wikilink("Nota"), ("Nota", None));
        assert_eq!(percent_decode("a%C3%B1o%2"), "año%2");
    }

    #[test]
    fn wikilinks_by_name() {
        let dir = tempfile::tempdir().unwrap();
        for f in ["Inicio.md", "A/Nota.md", "B/Nota.md", "A/foto.png"] {
            let path = dir.path().join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        let tree = FileTree::scan(dir.path()).unwrap();
        let resolver = LinkResolver::from_tree(&tree);
        let resolve_wikilink =
            |_: &FileTree, from: &VaultPath, name: &str| resolver.resolve_name(from, name);
        let from = p("B/Otra.md");
        assert_eq!(
            resolve_wikilink(&tree, &from, "inicio"),
            Resolution::Unique(p("Inicio.md"))
        );
        assert_eq!(
            resolve_wikilink(&tree, &from, "A/Nota"),
            Resolution::Unique(p("A/Nota.md"))
        );
        assert_eq!(
            resolve_wikilink(&tree, &from, "foto.png"),
            Resolution::Unique(p("A/foto.png"))
        );
        assert_eq!(
            resolve_wikilink(&tree, &from, "Nota"),
            Resolution::Ambiguous(vec![p("B/Nota.md"), p("A/Nota.md")]),
            "primero la de la misma carpeta"
        );
        assert_eq!(resolve_wikilink(&tree, &from, "nada"), Resolution::Missing);
        assert_eq!(
            resolve_wikilink(&tree, &from, "NOTA.md").best(),
            Some(&p("B/Nota.md")),
            "extensión opcional, sin mayúsculas"
        );
        assert_eq!(resolver.shortest_name(&from, &p("Inicio.md")), "Inicio");
        assert_eq!(resolver.shortest_name(&from, &p("A/Nota.md")), "A/Nota");
        assert_eq!(resolver.shortest_name(&from, &p("A/foto.png")), "foto.png");
        assert_eq!(
            resolver.resolve(&from, LinkKind::Markdown, "../A/Nota"),
            Resolution::Unique(p("A/Nota.md"))
        );
        assert_eq!(
            resolver.resolve(&from, LinkKind::Markdown, "../A/x.md"),
            Resolution::Missing
        );
    }

    #[test]
    fn relative_links_are_encoded() {
        assert_eq!(
            relative_link(&p("A/B/x.md"), &p("A/C/Mi nota.md")),
            "../C/Mi%20nota.md"
        );
        assert_eq!(
            relative_link(&p("x.md"), &p("A/y (1).md")),
            "A/y%20%281%29.md"
        );
        assert_eq!(relative_link(&p("A/x.md"), &p("A/ñ.md")), "ñ.md");
        assert_eq!(
            resolve_relative(
                &p("A/B/x.md"),
                &relative_link(&p("A/B/x.md"), &p("C/Mi nota#1.md"))
            ),
            Some(p("C/Mi nota#1.md")),
            "ida y vuelta"
        );
    }
}
