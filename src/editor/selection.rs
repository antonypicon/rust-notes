//! Selección y movimientos por palabra sobre el buffer.
//!
//! Hay una única selección por documento. La selección múltiple queda como
//! evolución (Fase 7): bastará con convertir `Selection` en una lista
//! ordenada y aplicar cada comando a todas.

use std::ops::Range;

use super::buffer::Buffer;

/// `anchor` es el extremo fijo y `head` el que mueve el usuario (el cursor).
/// Con `anchor == head` es un cursor sin selección.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub fn caret(pos: usize) -> Self {
        Self {
            anchor: pos,
            head: pos,
        }
    }

    pub fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head }
    }

    pub fn range(self) -> Range<usize> {
        self.start()..self.end()
    }

    pub fn start(self) -> usize {
        self.anchor.min(self.head)
    }

    pub fn end(self) -> usize {
        self.anchor.max(self.head)
    }

    pub fn is_empty(self) -> bool {
        self.anchor == self.head
    }

    /// Mueve el cursor a `pos`; si `extend` es falso la selección se colapsa.
    pub fn moved_to(self, pos: usize, extend: bool) -> Self {
        if extend {
            Self::new(self.anchor, pos)
        } else {
            Self::caret(pos)
        }
    }

    pub fn clamped(self, len: usize) -> Self {
        Self::new(self.anchor.min(len), self.head.min(len))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Punct,
    Newline,
}

fn class(c: char) -> Class {
    if c == '\n' {
        Class::Newline
    } else if c.is_whitespace() {
        Class::Space
    } else if is_word_char(c) {
        Class::Word
    } else {
        Class::Punct
    }
}

/// Caracteres que forman palabras para moverse y seleccionar.
pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Inicio de la palabra anterior (`Ctrl+←`). Un salto de línea es una
/// parada propia, como en la mayoría de editores.
pub fn word_left(buf: &Buffer, pos: usize) -> usize {
    let mut i = pos.min(buf.len_chars());
    let prev = |i: usize| buf.char(i - 1).map(class);
    if i == 0 {
        return 0;
    }
    if prev(i) == Some(Class::Newline) {
        return i - 1;
    }
    while i > 0 && prev(i) == Some(Class::Space) {
        i -= 1;
    }
    let Some(kind) = (i > 0).then(|| prev(i)).flatten() else {
        return i;
    };
    if kind == Class::Newline {
        return i;
    }
    while i > 0 && prev(i) == Some(kind) {
        i -= 1;
    }
    i
}

/// Final de la palabra siguiente (`Ctrl+→`).
pub fn word_right(buf: &Buffer, pos: usize) -> usize {
    let len = buf.len_chars();
    let mut i = pos.min(len);
    let at = |i: usize| buf.char(i).map(class);
    if at(i) == Some(Class::Newline) {
        return i + 1;
    }
    while i < len && at(i) == Some(Class::Space) {
        i += 1;
    }
    let Some(kind) = at(i) else {
        return i;
    };
    if kind == Class::Newline {
        return i;
    }
    while i < len && at(i) == Some(kind) {
        i += 1;
    }
    i
}

/// Palabra (o racha de puntuación o espacios) bajo `pos`, para el doble clic.
pub fn word_at(buf: &Buffer, pos: usize) -> Range<usize> {
    let len = buf.len_chars();
    let pos = pos.min(len);
    let kind = match (
        buf.char(pos).map(class),
        pos.checked_sub(1).and_then(|p| buf.char(p)).map(class),
    ) {
        (Some(Class::Word), _) | (_, None) => buf.char(pos).map(class),
        (_, Some(Class::Word)) => Some(Class::Word),
        (here, _) => here,
    };
    let Some(kind) = kind.filter(|k| *k != Class::Newline) else {
        return pos..pos;
    };
    let mut start = pos;
    while start > 0 && buf.char(start - 1).map(class) == Some(kind) {
        start -= 1;
    }
    let mut end = pos;
    while end < len && buf.char(end).map(class) == Some(kind) {
        end += 1;
    }
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_motions() {
        let b = Buffer::new("hola, mundo\n  adiós");
        assert_eq!(word_right(&b, 0), 4);
        assert_eq!(word_right(&b, 4), 5, "la puntuación es una parada");
        assert_eq!(word_right(&b, 5), 11);
        assert_eq!(word_right(&b, 11), 12, "cruza el salto de línea");
        assert_eq!(word_right(&b, 12), 19);
        assert_eq!(word_left(&b, 19), 14);
        assert_eq!(word_left(&b, 14), 12);
        assert_eq!(word_left(&b, 12), 11);
        assert_eq!(word_left(&b, 11), 6);
        assert_eq!(word_left(&b, 0), 0);
    }

    #[test]
    fn word_under_cursor() {
        let b = Buffer::new("una palabra_larga aquí");
        assert_eq!(word_at(&b, 6), 4..17);
        assert_eq!(word_at(&b, 17), 4..17, "al final de la palabra también");
        assert_eq!(word_at(&b, 22), 18..22);
        assert_eq!(word_at(&Buffer::new(""), 0), 0..0);
    }

    #[test]
    fn selection_basics() {
        let s = Selection::new(5, 2);
        assert_eq!(s.range(), 2..5);
        assert_eq!(s.moved_to(7, true), Selection::new(5, 7));
        assert_eq!(s.moved_to(7, false), Selection::caret(7));
        assert_eq!(Selection::new(9, 9).clamped(3), Selection::caret(3));
    }
}
