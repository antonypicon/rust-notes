//! Qué se dibuja: nodos (notas) y aristas (enlaces) tras aplicar los filtros.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::core::VaultPath;
use crate::core::graph::KnowledgeGraph;
use crate::core::path::is_within;
use crate::core::tags::tag_key;

/// Filtros de la vista de grafo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphFilter {
    /// `Some(n)`: grafo local de la nota activa hasta `n` saltos.
    pub local: Option<u8>,
    /// Clave de etiqueta (incluye las anidadas).
    pub tag: Option<String>,
    /// Solo notas dentro de esta carpeta (vacío: todas).
    pub folder: String,
    /// Mostrar notas sin enlaces visibles.
    pub orphans: bool,
}

impl Default for GraphFilter {
    fn default() -> Self {
        Self {
            local: None,
            tag: None,
            folder: String::new(),
            orphans: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GraphNode {
    pub path: VaultPath,
    pub title: String,
    /// Aristas visibles.
    pub degree: u32,
    /// Índice en [`GraphModel::groups`]; `None`: sin etiqueta o grupo poco común.
    pub group: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GraphModel {
    pub nodes: Vec<GraphNode>,
    /// Aristas sin dirección ni repeticiones, `a < b`.
    pub edges: Vec<(u32, u32)>,
    /// Nota activa en el grafo local.
    pub center: Option<u32>,
    /// Grupos de color: raíz de la primera etiqueta de cada nota, de más a
    /// menos notas, como mucho [`MAX_GROUPS`].
    pub groups: Vec<String>,
}

/// Más grupos ya no se distinguen a simple vista; el resto queda sin color.
pub const MAX_GROUPS: usize = 8;

impl GraphModel {
    pub fn build(graph: &KnowledgeGraph, filter: &GraphFilter, active: Option<&VaultPath>) -> Self {
        let mut adjacency: HashMap<&VaultPath, Vec<&VaultPath>> = HashMap::new();
        for (a, b) in graph.note_links() {
            adjacency.entry(a).or_default().push(b);
            adjacency.entry(b).or_default().push(a);
        }

        let mut keep: HashSet<&VaultPath> = match (filter.local, active) {
            (Some(depth), Some(start)) if graph.note(start).is_some() => {
                let mut seen = HashSet::from([start]);
                let mut queue = VecDeque::from([(start, 0)]);
                while let Some((path, d)) = queue.pop_front() {
                    if d == depth {
                        continue;
                    }
                    for next in adjacency.get(path).into_iter().flatten() {
                        if seen.insert(next) {
                            queue.push_back((next, d + 1));
                        }
                    }
                }
                seen
            }
            (Some(_), _) => HashSet::new(),
            (None, _) => graph.notes().map(|(p, _)| p).collect(),
        };
        let folder = VaultPath::parse(filter.folder.trim().trim_matches('/')).ok();
        let tagged: Option<HashSet<&VaultPath>> = filter
            .tag
            .as_ref()
            .map(|t| graph.notes_with_tag(t).into_iter().collect());
        keep.retain(|p| {
            // La nota central del grafo local se muestra siempre.
            (active == Some(*p) && filter.local.is_some())
                || (folder
                    .as_ref()
                    .is_none_or(|f| f.is_root() || is_within(p, f))
                    && tagged.as_ref().is_none_or(|t| t.contains(p)))
        });

        let mut paths: Vec<&VaultPath> = keep.iter().copied().collect();
        paths.sort();
        let index: HashMap<&VaultPath, u32> = paths
            .iter()
            .enumerate()
            .map(|(i, p)| (*p, i as u32))
            .collect();
        let mut edges: Vec<(u32, u32)> = graph
            .note_links()
            .filter_map(|(a, b)| {
                let (a, b) = (*index.get(a)?, *index.get(b)?);
                (a != b).then_some((a.min(b), a.max(b)))
            })
            .collect();
        edges.sort_unstable();
        edges.dedup();

        let mut degree = vec![0u32; paths.len()];
        for &(a, b) in &edges {
            degree[a as usize] += 1;
            degree[b as usize] += 1;
        }
        let center = active
            .and_then(|a| index.get(a).copied())
            .filter(|_| filter.local.is_some());
        let mut model = Self {
            nodes: paths
                .iter()
                .zip(&degree)
                .map(|(path, &degree)| GraphNode {
                    title: graph
                        .note(path)
                        .and_then(|n| n.title.clone())
                        .unwrap_or_else(|| path.file_stem().to_owned()),
                    path: (*path).clone(),
                    degree,
                    group: None,
                })
                .collect(),
            edges,
            center,
            groups: Vec::new(),
        };
        if !filter.orphans {
            model.retain(|i, n| n.degree > 0 || Some(i) == center);
        }
        model.group_by_tag(graph);
        model
    }

    /// Asigna a cada nodo el grupo de la raíz de su primera etiqueta
    /// (`#ideas/activas` → `ideas`). Se cuenta sobre los nodos visibles.
    fn group_by_tag(&mut self, graph: &KnowledgeGraph) {
        let roots: Vec<Option<&str>> = self
            .nodes
            .iter()
            .map(|n| {
                let tag = graph.note(&n.path)?.tags.first()?;
                tag.split('/').next()
            })
            .collect();
        // clave → (nombre mostrado, notas)
        let mut count: HashMap<String, (&str, usize)> = HashMap::new();
        for root in roots.iter().flatten() {
            count.entry(tag_key(root)).or_insert((root, 0)).1 += 1;
        }
        let mut ranked: Vec<(String, &str, usize)> = count
            .into_iter()
            .map(|(k, (name, n))| (k, name, n))
            .collect();
        ranked.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        ranked.truncate(MAX_GROUPS);
        let index: HashMap<&str, u32> = ranked
            .iter()
            .enumerate()
            .map(|(i, (k, ..))| (k.as_str(), i as u32))
            .collect();
        for (node, root) in self.nodes.iter_mut().zip(&roots) {
            node.group = root.and_then(|r| index.get(tag_key(r).as_str()).copied());
        }
        self.groups = ranked
            .iter()
            .map(|(_, name, _)| (*name).to_owned())
            .collect();
    }

    /// Conserva los nodos que cumplen `keep` y renumera las aristas.
    fn retain(&mut self, keep: impl Fn(u32, &GraphNode) -> bool) {
        let mut map = vec![None; self.nodes.len()];
        let mut nodes = Vec::new();
        for (i, node) in std::mem::take(&mut self.nodes).into_iter().enumerate() {
            if keep(i as u32, &node) {
                map[i] = Some(nodes.len() as u32);
                nodes.push(node);
            }
        }
        self.nodes = nodes;
        self.edges = self
            .edges
            .iter()
            .filter_map(|&(a, b)| Some((map[a as usize]?, map[b as usize]?)))
            .collect();
        self.center = self.center.and_then(|c| map[c as usize]);
    }

    /// Vecinos de `node` (recorre las aristas: solo para interacción puntual).
    pub fn neighbors(&self, node: u32) -> impl Iterator<Item = u32> + '_ {
        self.edges.iter().filter_map(move |&(a, b)| match node {
            n if n == a => Some(b),
            n if n == b => Some(a),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::analysis::analyze;
    use crate::core::graph::NoteSummary;
    use crate::core::links::LinkResolver;

    fn p(s: &str) -> VaultPath {
        VaultPath::parse(s).unwrap()
    }

    /// a ↔ b → c → d, e (huérfana, #x), P/f → a (#x/y).
    fn graph() -> KnowledgeGraph {
        let notes = [
            ("a.md", "[[b]]"),
            ("b.md", "[[a]] [[c]] [[c]]"),
            ("c.md", "# Título C\n[[d]]"),
            ("d.md", ""),
            ("e.md", "#x"),
            ("P/f.md", "[[a]] #x/y"),
        ];
        let map: HashMap<_, _> = notes
            .iter()
            .map(|(path, text)| (p(path), NoteSummary::from(&analyze(text))))
            .collect();
        KnowledgeGraph::build(map, LinkResolver::new(notes.iter().map(|(n, _)| p(n))))
    }

    fn names(m: &GraphModel) -> Vec<&str> {
        m.nodes.iter().map(|n| n.path.file_stem()).collect()
    }

    #[test]
    fn global_graph_dedups_edges_and_titles() {
        let m = GraphModel::build(&graph(), &GraphFilter::default(), None);
        assert_eq!(names(&m), ["f", "a", "b", "c", "d", "e"]);
        assert_eq!(
            m.edges.len(),
            4,
            "a-b se enlazan en ambos sentidos; b-c dos veces"
        );
        assert_eq!(m.nodes[3].title, "Título C");
        assert_eq!(m.nodes[2].degree, 2);
        assert_eq!(m.center, None);
        let b = 2;
        let mut n: Vec<_> = m.neighbors(b).collect();
        n.sort();
        assert_eq!(n, [1, 3]);
    }

    #[test]
    fn filters() {
        let g = graph();
        let local = |depth| GraphFilter {
            local: Some(depth),
            ..GraphFilter::default()
        };
        let m = GraphModel::build(&g, &local(1), Some(&p("b.md")));
        assert_eq!(names(&m), ["a", "b", "c"]);
        assert_eq!(m.center, Some(1));
        let m = GraphModel::build(&g, &local(2), Some(&p("b.md")));
        assert_eq!(names(&m), ["f", "a", "b", "c", "d"]);
        assert!(GraphModel::build(&g, &local(1), None).nodes.is_empty());

        let tag = GraphFilter {
            tag: Some("x".into()),
            ..GraphFilter::default()
        };
        assert_eq!(names(&GraphModel::build(&g, &tag, None)), ["f", "e"]);
        let folder = GraphFilter {
            folder: "P/".into(),
            ..GraphFilter::default()
        };
        assert_eq!(names(&GraphModel::build(&g, &folder, None)), ["f"]);
        let no_orphans = GraphFilter {
            orphans: false,
            ..GraphFilter::default()
        };
        let m = GraphModel::build(&g, &no_orphans, None);
        assert_eq!(names(&m), ["f", "a", "b", "c", "d"]);
        assert_eq!(m.edges.len(), 4);
        // El centro del grafo local se conserva aunque quede sin aristas.
        let lonely = GraphFilter {
            local: Some(1),
            orphans: false,
            ..GraphFilter::default()
        };
        let m = GraphModel::build(&g, &lonely, Some(&p("e.md")));
        assert_eq!((names(&m), m.center), (vec!["e"], Some(0)));
    }

    #[test]
    fn groups_by_first_tag_root() {
        let m = GraphModel::build(&graph(), &GraphFilter::default(), None);
        // e (#x) y P/f (#x/y) comparten grupo; el resto no tiene etiqueta.
        assert_eq!(m.groups, ["x"]);
        let groups: Vec<_> = m.nodes.iter().map(|n| n.group).collect();
        assert_eq!(groups, [Some(0), None, None, None, None, Some(0)]);
    }
}
