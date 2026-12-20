//! Búsqueda y reemplazo dentro del documento.
//!
//! La búsqueda trabaja sobre los caracteres del rope (sin copiar el texto) con
//! KMP, así que es lineal incluso en archivos grandes. La comparación sin
//! distinguir mayúsculas pliega cada carácter a otro único carácter, de modo
//! que las posiciones coinciden siempre con las del texto original.

use std::ops::Range;

use ropey::Rope;

use super::selection::is_word_char;

/// Límite de coincidencias: más allá no aporta nada y solo cuesta memoria.
pub const MAX_MATCHES: usize = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FindOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
}

/// Estado de la barra de búsqueda de un documento (sin egui).
#[derive(Debug, Clone, Default)]
pub struct FindState {
    pub open: bool,
    pub show_replace: bool,
    pub query: String,
    pub replacement: String,
    pub options: FindOptions,
    /// La UI debe enfocar el campo de búsqueda en el próximo frame.
    pub focus_request: bool,
    matches: Vec<Range<usize>>,
    current: Option<usize>,
    /// (consulta, opciones, versión del texto) con la que se calcularon.
    computed_for: Option<(String, FindOptions, u64)>,
}

impl FindState {
    pub fn matches(&self) -> &[Range<usize>] {
        &self.matches
    }

    pub fn current(&self) -> Option<usize> {
        self.current
    }

    pub fn current_match(&self) -> Option<Range<usize>> {
        self.current.and_then(|i| self.matches.get(i).cloned())
    }

    /// Recalcula si cambió la consulta, las opciones o el texto.
    pub(super) fn refresh(&mut self, rope: &Rope, version: u64, caret: usize) {
        let key = (self.query.clone(), self.options, version);
        if self.computed_for.as_ref() == Some(&key) {
            return;
        }
        self.matches = find_all(rope, &self.query, self.options);
        self.computed_for = Some(key);
        // La coincidencia actual es la primera a partir del cursor.
        self.current = if self.matches.is_empty() {
            None
        } else {
            Some(
                self.matches
                    .iter()
                    .position(|m| m.start >= caret)
                    .unwrap_or(0),
            )
        };
    }

    /// Actualiza las coincidencias tras sustituir `removed` caracteres en
    /// `start` por `inserted`, sin volver a recorrer todo el documento: las
    /// coincidencias lejos de la edición se conservan (desplazadas) y solo se
    /// busca de nuevo alrededor de ella. Coste O(coincidencias + edición).
    ///
    /// Con patrones que se solapan consigo mismos («aa» en «aaaa») el reparto
    /// sin solapes cerca de la edición puede diferir del de una búsqueda
    /// completa; ambas son selecciones válidas de apariciones reales.
    pub(super) fn on_edit(
        &mut self,
        rope: &Rope,
        edit: (usize, usize, usize),
        versions: (u64, u64),
    ) {
        let (start, removed, inserted) = edit;
        let Some(computed) = self.computed_for.as_mut() else {
            return;
        };
        if computed.2 != versions.0 || self.matches.len() >= MAX_MATCHES {
            self.computed_for = None;
            return;
        }
        computed.2 = versions.1;
        let query_len = self.query.chars().count();
        let current = self.current_match();
        let old_end = start + removed;
        let new_end = start + inserted;
        // Sin tocar: terminan antes de la edición (el carácter siguiente,
        // relevante para «palabra completa», tampoco cambia).
        let keep = self.matches.partition_point(|m| m.end < start);
        let tail_from = self.matches.partition_point(|m| m.start <= old_end);
        let mut tail: Vec<Range<usize>> = self.matches[tail_from..]
            .iter()
            .map(|m| m.start - removed + inserted..m.end - removed + inserted)
            .collect();
        self.matches.truncate(keep);
        let lo = start
            .saturating_sub(query_len + 1)
            .max(self.matches.last().map_or(0, |m| m.end));
        let hi = (new_end + query_len + 1)
            .min(rope.len_chars())
            .min(tail.first().map_or(usize::MAX, |m| m.end));
        if lo < hi {
            let local = find_in(rope, &self.query, self.options, lo..hi);
            let last_end = local.last().map(|m| m.end);
            self.matches.extend(local);
            if let Some(end) = last_end {
                tail.retain(|m| m.start >= end);
            }
        }
        self.matches.append(&mut tail);
        // La actual sigue siendo la misma si sobrevivió; si no, la primera
        // tras la edición.
        let current_start = current.map(|m| {
            if m.end < start {
                m.start
            } else if m.start > old_end {
                m.start - removed + inserted
            } else {
                new_end
            }
        });
        self.current = match (current_start, self.matches.is_empty()) {
            (_, true) => None,
            (Some(at), false) => Some(
                self.matches
                    .partition_point(|m| m.start < at)
                    .min(self.matches.len() - 1),
            ),
            (None, false) => None,
        };
    }

    /// Avanza (o retrocede) a la coincidencia siguiente desde `caret`.
    pub(super) fn step(&mut self, caret: usize, forward: bool) -> Option<Range<usize>> {
        if self.matches.is_empty() {
            return None;
        }
        let n = self.matches.len();
        let index = if forward {
            self.matches
                .iter()
                .position(|m| m.start >= caret)
                .unwrap_or(0)
        } else {
            self.matches
                .iter()
                .rposition(|m| m.end < caret)
                .unwrap_or(n - 1)
        };
        self.current = Some(index);
        self.matches.get(index).cloned()
    }
}

fn fold(c: char, case_sensitive: bool) -> char {
    if case_sensitive {
        return c;
    }
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

/// Todas las apariciones de `query` (rangos de caracteres, sin solaparse).
pub fn find_all(rope: &Rope, query: &str, options: FindOptions) -> Vec<Range<usize>> {
    find_in(rope, query, options, 0..rope.len_chars())
}

/// Apariciones contenidas por completo en `within` (los límites de palabra
/// se comprueban con el texto de alrededor).
fn find_in(
    rope: &Rope,
    query: &str,
    options: FindOptions,
    within: Range<usize>,
) -> Vec<Range<usize>> {
    let pattern: Vec<char> = query
        .chars()
        .map(|c| fold(c, options.case_sensitive))
        .collect();
    if pattern.is_empty() {
        return Vec::new();
    }
    // Tabla de prefijos de KMP.
    let mut prefix = vec![0usize; pattern.len()];
    let mut k = 0;
    for i in 1..pattern.len() {
        while k > 0 && pattern[i] != pattern[k] {
            k = prefix[k - 1];
        }
        if pattern[i] == pattern[k] {
            k += 1;
        }
        prefix[i] = k;
    }
    let first = pattern[0];
    let mut out = Vec::new();
    let mut matched = 0;
    let mut last_end = 0;
    // Recorrido por bytes de los fragmentos del rope: los ASCII (la mayoría
    // del texto) se comparan sin decodificar; el resto se decodifica.
    let (chunks, _, mut i, _) = rope.chunks_at_char(within.start);
    'scan: for chunk in chunks {
        let bytes = chunk.as_bytes();
        let mut pos = 0;
        while pos < bytes.len() {
            if i >= within.end {
                break 'scan;
            }
            let b = bytes[pos];
            let (c, width) = if b < 0x80 {
                (b as char, 1)
            } else {
                // `pos` está siempre en un límite de carácter.
                let c = chunk[pos..]
                    .chars()
                    .next()
                    .unwrap_or(char::REPLACEMENT_CHARACTER);
                (c, c.len_utf8())
            };
            pos += width;
            let at = i;
            i += 1;
            if at < within.start {
                continue;
            }
            // Atajo frecuente: sin coincidencia parcial y carácter que no
            // puede empezar una.
            let c = fold(c, options.case_sensitive);
            if matched == 0 && c != first {
                continue;
            }
            while matched > 0 && c != pattern[matched] {
                matched = prefix[matched - 1];
            }
            if c == pattern[matched] {
                matched += 1;
            }
            if matched == pattern.len() {
                let start = at + 1 - pattern.len();
                let end = at + 1;
                matched = prefix[matched - 1];
                if start < last_end.max(within.start)
                    || (options.whole_word && !is_whole_word(rope, start, end))
                {
                    continue;
                }
                out.push(start..end);
                last_end = end;
                if out.len() >= MAX_MATCHES {
                    break 'scan;
                }
            }
        }
    }
    out
}

fn is_whole_word(rope: &Rope, start: usize, end: usize) -> bool {
    let before = start.checked_sub(1).map(|i| rope.char(i));
    let after = (end < rope.len_chars()).then(|| rope.char(end));
    !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(text: &str, q: &str, case_sensitive: bool, whole_word: bool) -> Vec<Range<usize>> {
        find_all(
            &Rope::from_str(text),
            q,
            FindOptions {
                case_sensitive,
                whole_word,
            },
        )
    }

    #[test]
    fn finds_without_overlaps_and_folds_case() {
        assert_eq!(find("aaaa", "aa", false, false), [0..2, 2..4]);
        assert_eq!(find("Árbol y árbol", "ÁRBOL", false, false), [0..5, 8..13]);
        assert_eq!(find("Árbol y árbol", "árbol", true, false), vec![8..13]);
        assert_eq!(find("abcabd", "abd", false, false), vec![3..6]);
        assert!(find("abc", "", false, false).is_empty());
    }

    #[test]
    fn whole_words() {
        assert_eq!(find("cata gato cat", "cat", false, true), vec![10..13]);
        assert_eq!(find("cat_x cat.", "cat", false, true), vec![6..9]);
    }

    #[test]
    fn edits_update_matches_locally() {
        let mut rope = Rope::from_str("gato x gato y gato");
        let mut f = FindState {
            query: "gato".into(),
            ..Default::default()
        };
        f.refresh(&rope, 1, 0);
        // Reemplazar «x» por «gato gato» y comprobar contra una búsqueda completa.
        for (version, (start, removed, text)) in
            [(7, 1, "gato gato"), (0, 2, ""), (3, 0, "o"), (5, 6, "")]
                .into_iter()
                .enumerate()
        {
            rope.remove(start..start + removed);
            rope.insert(start, text);
            let v = version as u64 + 1;
            f.on_edit(&rope, (start, removed, text.chars().count()), (v, v + 1));
            assert_eq!(
                f.matches(),
                find_all(&rope, "gato", f.options),
                "tras la edición {version}"
            );
            assert_eq!(f.computed_for.as_ref().map(|c| c.2), Some(v + 1));
        }
    }

    #[test]
    fn stepping_wraps_around() {
        let rope = Rope::from_str("x a x b x");
        let mut f = FindState {
            query: "x".into(),
            ..Default::default()
        };
        f.refresh(&rope, 1, 3);
        assert_eq!(f.current(), Some(1), "la primera tras el cursor");
        assert_eq!(f.step(9, true), Some(0..1), "vuelve al principio");
        assert_eq!(f.step(0, false), Some(8..9), "y al final hacia atrás");
        assert_eq!(f.step(8, false), Some(4..5));
    }
}
