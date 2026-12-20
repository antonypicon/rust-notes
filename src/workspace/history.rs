//! Historial de navegación atrás/adelante entre documentos.

use crate::core::VaultPath;
use crate::core::path::{is_within, rebase};

const MAX_ENTRIES: usize = 100;

#[derive(Debug, Default, Clone)]
pub struct NavHistory {
    back: Vec<VaultPath>,
    forward: Vec<VaultPath>,
}

impl NavHistory {
    /// Registra una navegación de `from` a `to`. Borra el historial "adelante".
    pub fn visit(&mut self, from: Option<&VaultPath>, to: &VaultPath) {
        if let Some(from) = from
            && from != to
        {
            if self.back.last() != Some(from) {
                self.back.push(from.clone());
            }
            if self.back.len() > MAX_ENTRIES {
                self.back.remove(0);
            }
            self.forward.clear();
        }
    }

    /// ¿Hay algún destino atrás distinto del documento actual?
    pub fn can_go_back(&self, current: Option<&VaultPath>) -> bool {
        self.back.iter().any(|p| Some(p) != current)
    }

    /// ¿Hay algún destino adelante distinto del documento actual?
    pub fn can_go_forward(&self, current: Option<&VaultPath>) -> bool {
        self.forward.iter().any(|p| Some(p) != current)
    }

    pub fn go_back(&mut self, current: Option<&VaultPath>) -> Option<VaultPath> {
        step(&mut self.back, &mut self.forward, current)
    }

    pub fn go_forward(&mut self, current: Option<&VaultPath>) -> Option<VaultPath> {
        step(&mut self.forward, &mut self.back, current)
    }

    /// Actualiza entradas tras renombrar o mover (incluye contenido de carpetas).
    pub fn rename(&mut self, from: &VaultPath, to: &VaultPath) {
        for entry in self.back.iter_mut().chain(self.forward.iter_mut()) {
            if let Some(new) = rebase(entry, from, to) {
                *entry = new;
            }
        }
    }

    /// Elimina entradas de `path` (o contenidas en él).
    pub fn remove(&mut self, path: &VaultPath) {
        self.back.retain(|p| !is_within(p, path));
        self.forward.retain(|p| !is_within(p, path));
    }
}

/// Saca de `from` el primer destino distinto del documento actual (cerrar una
/// pestaña o cambiar con Ctrl+Tab puede dejar el actual en la cima de la pila)
/// y apila el actual en `to`. Así un paso atrás/adelante nunca es un no-op.
fn step(
    from: &mut Vec<VaultPath>,
    to: &mut Vec<VaultPath>,
    current: Option<&VaultPath>,
) -> Option<VaultPath> {
    let target = loop {
        let candidate = from.pop()?;
        if Some(&candidate) != current {
            break candidate;
        }
    };
    if let Some(c) = current {
        to.push(c.clone());
    }
    Some(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> VaultPath {
        VaultPath::parse(s).unwrap()
    }

    #[test]
    fn back_and_forward() {
        let mut h = NavHistory::default();
        h.visit(None, &p("a"));
        h.visit(Some(&p("a")), &p("b"));
        h.visit(Some(&p("b")), &p("c"));
        assert_eq!(h.go_back(Some(&p("c"))), Some(p("b")));
        assert_eq!(h.go_back(Some(&p("b"))), Some(p("a")));
        assert_eq!(h.go_back(Some(&p("a"))), None);
        assert_eq!(h.go_forward(Some(&p("a"))), Some(p("b")));
        h.visit(Some(&p("b")), &p("d"));
        assert!(!h.can_go_forward(None), "navegar borra el futuro");
    }

    #[test]
    fn stepping_skips_entries_equal_to_current() {
        // Ctrl+Tab de A a D y luego se cierra D: volvemos a A sin visita.
        let mut h = NavHistory::default();
        h.visit(Some(&p("a")), &p("d"));
        assert_eq!(
            h.go_back(Some(&p("a"))),
            None,
            "atrás no puede ser un no-op"
        );
        assert!(
            !h.can_go_forward(None),
            "un paso fallido no llena «adelante»"
        );

        let mut h = NavHistory::default();
        h.visit(Some(&p("b")), &p("a"));
        h.visit(Some(&p("a")), &p("d"));
        assert_eq!(
            h.go_back(Some(&p("a"))),
            Some(p("b")),
            "salta la entrada igual al actual"
        );
        assert_eq!(h.go_forward(Some(&p("b"))), Some(p("a")));
    }

    #[test]
    fn rename_and_remove_update_entries() {
        let mut h = NavHistory::default();
        h.visit(Some(&p("F/x.md")), &p("y.md"));
        h.visit(Some(&p("y.md")), &p("z.md"));
        h.rename(&p("F"), &p("G"));
        assert_eq!(h.go_back(Some(&p("z.md"))), Some(p("y.md")));
        assert_eq!(h.go_back(Some(&p("y.md"))), Some(p("G/x.md")));
        h.remove(&p("G"));
        h.remove(&p("y.md"));
        assert!(!h.can_go_back(None));
        assert_eq!(h.go_forward(None), Some(p("z.md")));
        assert!(!h.can_go_forward(None));
    }

    #[test]
    fn rebase_requires_component_boundary() {
        assert_eq!(rebase(&p("F/a"), &p("F"), &p("G")), Some(p("G/a")));
        assert_eq!(rebase(&p("FF/a"), &p("F"), &p("G")), None);
        assert!(is_within(&p("F/a"), &p("F")));
        assert!(!is_within(&p("FF"), &p("F")));
    }
}
