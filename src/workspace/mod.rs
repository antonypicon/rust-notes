//! Espacio de trabajo: documentos abiertos (pestañas), pestaña activa e
//! historial de navegación. Independiente de egui.

mod document;
mod history;

pub use crate::core::path::{is_within, rebase};
pub use document::{
    DiskOutcome, DiskState, DocId, DocKind, Document, LoadState, LoadedDoc, SaveFailure,
    SaveRequest, ViewMode,
};
pub use history::NavHistory;

use crate::core::VaultPath;

#[derive(Debug, Default)]
pub struct Workspace {
    docs: Vec<Document>,
    active: Option<DocId>,
    next_id: u64,
    pub history: NavHistory,
    /// Área central dividida: (izquierda, derecha). La activa es una de las
    /// dos (el panel con el foco); activar otra pestaña la muestra en ese panel.
    split: Option<(DocId, DocId)>,
}

/// Resultado de [`Workspace::open`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Opened {
    pub id: DocId,
    /// `true` si se creó una pestaña nueva (hay que cargar el contenido).
    pub created: bool,
}

impl Workspace {
    pub fn docs(&self) -> &[Document] {
        &self.docs
    }

    pub fn docs_mut(&mut self) -> impl Iterator<Item = &mut Document> {
        self.docs.iter_mut()
    }

    pub fn get(&self, id: DocId) -> Option<&Document> {
        self.docs.iter().find(|d| d.id == id)
    }

    pub fn get_mut(&mut self, id: DocId) -> Option<&mut Document> {
        self.docs.iter_mut().find(|d| d.id == id)
    }

    pub fn find(&self, path: &VaultPath) -> Option<&Document> {
        self.docs.iter().find(|d| d.path == *path)
    }

    pub fn active_id(&self) -> Option<DocId> {
        self.active
    }

    pub fn active(&self) -> Option<&Document> {
        self.active.and_then(|id| self.get(id))
    }

    pub fn active_mut(&mut self) -> Option<&mut Document> {
        let id = self.active?;
        self.get_mut(id)
    }

    pub fn split(&self) -> Option<(DocId, DocId)> {
        self.split
    }

    /// Divide el área: la pestaña activa pasa a la derecha y la anterior (o
    /// la siguiente) queda a la izquierda. Si ya estaba dividida, se une y
    /// queda la activa. Con una sola pestaña no hace nada; devuelve si cambió.
    pub fn toggle_split(&mut self) -> bool {
        if self.split.take().is_some() {
            return true;
        }
        let Some(index) = self
            .active
            .and_then(|a| self.docs.iter().position(|d| d.id == a))
        else {
            return false;
        };
        let other = index
            .checked_sub(1)
            .or((index + 1 < self.docs.len()).then_some(index + 1));
        let Some(other) = other else { return false };
        self.split = Some((self.docs[other].id, self.docs[index].id));
        true
    }

    /// Muestra `id` en el panel con el foco (o enfoca el panel que ya lo muestra).
    fn show(&mut self, id: DocId) {
        if let (Some((left, right)), Some(active)) = (&mut self.split, self.active)
            && id != *left
            && id != *right
        {
            if active == *left {
                *left = id;
            } else {
                *right = id;
            }
        }
        self.active = Some(id);
    }

    pub fn active_path(&self) -> Option<&VaultPath> {
        self.active().map(|d| &d.path)
    }

    pub fn has_unsaved(&self) -> bool {
        self.docs.iter().any(Document::is_dirty)
    }

    /// Abre (o enfoca) `path` y lo activa, registrando la navegación.
    pub fn open(&mut self, path: VaultPath, kind: DocKind) -> Opened {
        let from = self.active_path().cloned();
        self.history.visit(from.as_ref(), &path);
        self.open_without_history(path, kind)
    }

    /// Como [`Self::open`] pero sin tocar el historial (para atrás/adelante y
    /// restauración de sesión).
    pub fn open_without_history(&mut self, path: VaultPath, kind: DocKind) -> Opened {
        if let Some(doc) = self.docs.iter().find(|d| d.path == path) {
            let id = doc.id;
            self.show(id);
            return Opened { id, created: false };
        }
        let id = DocId(self.next_id);
        self.next_id += 1;
        // Nueva pestaña a la derecha de la activa.
        let index = self
            .active
            .and_then(|a| self.docs.iter().position(|d| d.id == a))
            .map_or(self.docs.len(), |i| i + 1);
        self.docs.insert(index, Document::new(id, path, kind));
        self.show(id);
        Opened { id, created: true }
    }

    pub fn activate(&mut self, id: DocId) {
        if self.get(id).is_some() && self.active != Some(id) {
            let from = self.active_path().cloned();
            if let Some(to) = self.get(id).map(|d| d.path.clone()) {
                self.history.visit(from.as_ref(), &to);
            }
            self.show(id);
        }
    }

    /// Cierra la pestaña; activa la vecina (derecha, si no izquierda).
    pub fn close(&mut self, id: DocId) -> Option<Document> {
        let index = self.docs.iter().position(|d| d.id == id)?;
        let doc = self.docs.remove(index);
        if self.split.is_some_and(|(l, r)| l == id || r == id) {
            // Queda el otro panel.
            let other = self.split.take().map(|(l, r)| if l == id { r } else { l });
            if self.active == Some(id) {
                self.active = other;
                return Some(doc);
            }
        }
        if self.active == Some(id) {
            self.active = self
                .docs
                .get(index)
                .or_else(|| index.checked_sub(1).and_then(|i| self.docs.get(i)))
                .map(|d| d.id);
        }
        Some(doc)
    }

    pub fn close_all(&mut self) {
        self.docs.clear();
        self.active = None;
        self.split = None;
    }

    /// Activa la pestaña siguiente (`step = 1`) o anterior (`-1`), cíclicamente.
    pub fn cycle(&mut self, step: isize) {
        let Some(current) = self
            .active
            .and_then(|a| self.docs.iter().position(|d| d.id == a))
        else {
            return;
        };
        let len = self.docs.len() as isize;
        let next = (current as isize + step).rem_euclid(len) as usize;
        let id = self.docs[next].id;
        self.activate(id);
    }

    /// Actualiza rutas tras renombrar/mover `from` → `to` (archivo o carpeta).
    pub fn rename(&mut self, from: &VaultPath, to: &VaultPath) {
        for doc in &mut self.docs {
            if let Some(new) = rebase(&doc.path, from, to) {
                doc.path = new;
            }
        }
        self.history.rename(from, to);
    }

    /// Cierra los documentos que estaban en `path` (archivo o carpeta).
    pub fn close_within(&mut self, path: &VaultPath) -> Vec<Document> {
        let ids: Vec<_> = self
            .docs
            .iter()
            .filter(|d| is_within(&d.path, path))
            .map(|d| d.id)
            .collect();
        self.history.remove(path);
        ids.into_iter().filter_map(|id| self.close(id)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> VaultPath {
        VaultPath::parse(s).unwrap()
    }

    #[test]
    fn split_panes_follow_focus() {
        let mut w = Workspace::default();
        assert!(!w.toggle_split(), "sin pestañas no se divide");
        let a = w.open(p("a.md"), DocKind::Note).id;
        assert!(!w.toggle_split(), "con una sola tampoco");
        let b = w.open(p("b.md"), DocKind::Note).id;
        assert!(w.toggle_split());
        assert_eq!(w.split(), Some((a, b)));
        // Abrir otra nota la muestra en el panel con el foco (derecha).
        let c = w.open(p("c.md"), DocKind::Note).id;
        assert_eq!(w.split(), Some((a, c)));
        // Enfocar la izquierda y activar b: b sustituye a a.
        w.activate(a);
        assert_eq!(
            w.split(),
            Some((a, c)),
            "activar un panel visible solo lo enfoca"
        );
        w.activate(b);
        assert_eq!((w.split(), w.active_id()), (Some((b, c)), Some(b)));
        // Cerrar un panel deja el otro como activo y une el área.
        w.close(b);
        assert_eq!((w.split(), w.active_id()), (None, Some(c)));
        assert!(w.toggle_split());
        assert!(w.toggle_split(), "volver a pulsar une");
        assert_eq!(w.split(), None);
    }

    #[test]
    fn open_reuses_tabs_and_inserts_after_active() {
        let mut w = Workspace::default();
        let a = w.open(p("a.md"), DocKind::Note);
        let b = w.open(p("b.md"), DocKind::Note);
        assert!(a.created && b.created);
        w.activate(a.id);
        let c = w.open(p("c.md"), DocKind::Note);
        let order: Vec<_> = w.docs().iter().map(|d| d.path.as_str()).collect();
        assert_eq!(order, ["a.md", "c.md", "b.md"]);
        let again = w.open(p("b.md"), DocKind::Note);
        assert_eq!(
            again,
            Opened {
                id: b.id,
                created: false
            }
        );
        assert_eq!(w.active_id(), Some(b.id));
        let _ = c;
    }

    #[test]
    fn close_activates_neighbour_and_cycle_wraps() {
        let mut w = Workspace::default();
        let a = w.open(p("a.md"), DocKind::Note).id;
        let b = w.open(p("b.md"), DocKind::Note).id;
        let c = w.open(p("c.md"), DocKind::Note).id;
        w.cycle(1);
        assert_eq!(w.active_id(), Some(a));
        w.cycle(-1);
        assert_eq!(w.active_id(), Some(c));
        w.activate(b);
        w.close(b);
        assert_eq!(w.active_id(), Some(c));
        w.close(c);
        assert_eq!(w.active_id(), Some(a));
        w.close(a);
        assert_eq!(w.active_id(), None);
    }

    #[test]
    fn rename_folder_updates_open_documents() {
        let mut w = Workspace::default();
        w.open(p("F/a.md"), DocKind::Note);
        w.open(p("FF/b.md"), DocKind::Note);
        w.rename(&p("F"), &p("G"));
        let paths: Vec<_> = w.docs().iter().map(|d| d.path.as_str()).collect();
        assert_eq!(paths, ["G/a.md", "FF/b.md"]);
        let closed = w.close_within(&p("G"));
        assert_eq!(closed.len(), 1);
        assert_eq!(w.docs().len(), 1);
    }

    #[test]
    fn history_follows_tab_activation() {
        let mut w = Workspace::default();
        let a = w.open(p("a.md"), DocKind::Note).id;
        w.open(p("b.md"), DocKind::Note);
        w.activate(a);
        let current = w.active_path().cloned();
        assert_eq!(w.history.go_back(current.as_ref()), Some(p("b.md")));
    }
}
