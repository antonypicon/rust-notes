//! Deshacer y rehacer con agrupación.
//!
//! Cada comando que cambia el texto produce una [`Transaction`]: la lista de
//! ediciones aplicadas en orden y la selección antes y después. Las
//! transacciones consecutivas de escritura (o de borrado) se fusionan para que
//! `Ctrl+Z` deshaga palabras y no letras sueltas.

use std::time::{Duration, Instant};

use super::selection::Selection;

/// Tiempo máximo entre pulsaciones para seguir en el mismo grupo.
const GROUP_WINDOW: Duration = Duration::from_millis(1000);
const MAX_TRANSACTIONS: usize = 500;

/// Una sustitución aplicada al texto, en posiciones del documento tal como
/// estaba justo antes de aplicarla.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub removed: String,
    pub inserted: String,
}

impl Edit {
    pub fn inserted_end(&self) -> usize {
        self.start + self.inserted.chars().count()
    }

    pub fn removed_end(&self) -> usize {
        self.start + self.removed.chars().count()
    }
}

#[derive(Debug, Clone)]
pub struct Transaction {
    pub edits: Vec<Edit>,
    pub before: Selection,
    pub after: Selection,
}

/// Qué tipo de cambio fue, para decidir si se agrupa con el anterior.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    /// Texto tecleado carácter a carácter.
    Typing,
    /// Retroceso o suprimir sin selección.
    Deleting,
    /// Todo lo demás (pegar, formato, reemplazar…): nunca se agrupa.
    Other,
}

#[derive(Debug, Default)]
pub struct History {
    undo: Vec<Transaction>,
    redo: Vec<Transaction>,
    /// Tipo y hora de la última transacción, si aún admite agrupación.
    open_group: Option<(EditKind, Instant)>,
}

impl History {
    pub fn record(&mut self, tx: Transaction, kind: EditKind, now: Instant) {
        self.redo.clear();
        if let Some(top) = self.undo.last_mut()
            && self.open_group.is_some_and(|(k, at)| {
                k == kind && now.saturating_duration_since(at) <= GROUP_WINDOW
            })
            && mergeable(top, &tx, kind)
        {
            top.edits.extend(tx.edits);
            top.after = tx.after;
        } else {
            self.undo.push(tx);
            if self.undo.len() > MAX_TRANSACTIONS {
                self.undo.remove(0);
            }
        }
        self.open_group = (kind != EditKind::Other).then_some((kind, now));
    }

    /// Cierra el grupo actual (p. ej. al mover el cursor).
    pub fn break_group(&mut self) {
        self.open_group = None;
    }

    /// Saca la última transacción para deshacerla; pasa a «rehacer».
    pub fn undo(&mut self) -> Option<Transaction> {
        let tx = self.undo.pop()?;
        self.redo.push(tx.clone());
        self.open_group = None;
        Some(tx)
    }

    pub fn redo(&mut self) -> Option<Transaction> {
        let tx = self.redo.pop()?;
        self.undo.push(tx.clone());
        self.open_group = None;
        Some(tx)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// ¿`next` continúa a `top`? Escritura contigua que no empieza una palabra
/// nueva tras un espacio, o borrado contiguo en la misma dirección.
fn mergeable(top: &Transaction, next: &Transaction, kind: EditKind) -> bool {
    let (Some(last), [edit]) = (top.edits.last(), next.edits.as_slice()) else {
        return false;
    };
    match kind {
        EditKind::Typing => {
            let typed_space = last.inserted.ends_with(char::is_whitespace);
            let continues_word = !typed_space || edit.inserted.starts_with(char::is_whitespace);
            edit.removed.is_empty()
                && !edit.inserted.contains('\n')
                && edit.start == last.inserted_end()
                && continues_word
        }
        EditKind::Deleting => {
            edit.inserted.is_empty()
                && last.inserted.is_empty()
                && (edit.removed_end() == last.start || edit.start == last.start)
        }
        EditKind::Other => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(start: usize, text: &str) -> Transaction {
        Transaction {
            edits: vec![Edit {
                start,
                removed: String::new(),
                inserted: text.into(),
            }],
            before: Selection::caret(start),
            after: Selection::caret(start + text.chars().count()),
        }
    }

    #[test]
    fn typing_is_grouped_by_word() {
        let mut h = History::default();
        let t = Instant::now();
        for (i, c) in "hola mundo".chars().enumerate() {
            h.record(typed(i, &c.to_string()), EditKind::Typing, t);
        }
        let last = h.undo().unwrap();
        assert_eq!(last.edits.len(), 5, "« mundo» sin el espacio: «mundo»");
        assert_eq!(last.before, Selection::caret(5));
        let first = h.undo().unwrap();
        assert_eq!(first.edits.len(), 5, "«hola »");
        assert!(h.undo().is_none());
        assert!(h.can_redo());
    }

    #[test]
    fn pauses_and_cursor_moves_break_groups() {
        let mut h = History::default();
        let t = Instant::now();
        h.record(typed(0, "a"), EditKind::Typing, t);
        h.record(typed(1, "b"), EditKind::Typing, t + Duration::from_secs(5));
        h.break_group();
        h.record(typed(2, "c"), EditKind::Typing, t + Duration::from_secs(5));
        assert_eq!(h.undo.len(), 3);
    }

    #[test]
    fn backspaces_are_grouped_and_new_edits_clear_redo() {
        let mut h = History::default();
        let t = Instant::now();
        let del = |start: usize| Transaction {
            edits: vec![Edit {
                start,
                removed: "x".into(),
                inserted: String::new(),
            }],
            before: Selection::caret(start + 1),
            after: Selection::caret(start),
        };
        h.record(del(3), EditKind::Deleting, t);
        h.record(del(2), EditKind::Deleting, t);
        assert_eq!(h.undo.len(), 1);
        h.undo();
        h.record(typed(0, "z"), EditKind::Other, t);
        assert!(!h.can_redo());
    }
}
