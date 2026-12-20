//! Estadísticas de un texto para la barra de estado y el inspector.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextStats {
    pub words: usize,
    pub chars: usize,
    pub lines: usize,
}

/// ¿Forma parte de una palabra a efectos de recuento? Letras y números de
/// cualquier escritura, más el apóstrofo (para «l'aigua», «don't»).
pub fn is_counted_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '\'' || c == '’'
}

/// Número de palabras (rachas de caracteres de palabra).
pub fn count_words(chars: impl Iterator<Item = char>) -> usize {
    let mut words = 0;
    let mut in_word = false;
    for c in chars {
        let word_char = is_counted_word_char(c);
        if word_char && !in_word {
            words += 1;
        }
        in_word = word_char;
    }
    words
}

impl TextStats {
    /// Recorrido único O(n). El editor mantiene las palabras de forma
    /// incremental con [`count_words`]; esto sirve de referencia en pruebas.
    pub fn of(text: &str) -> Self {
        let lines = if text.is_empty() {
            0
        } else {
            text.lines().count()
        };
        Self {
            words: count_words(text.chars()),
            chars: text.chars().count(),
            lines,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts() {
        assert_eq!(TextStats::of(""), TextStats::default());
        let s = TextStats::of("# Título\n\nCañón y año, 2026.\n");
        assert_eq!(s.words, 5);
        assert_eq!(s.lines, 3);
        assert_eq!(s.chars, 29);
        assert_eq!(TextStats::of("sin salto").lines, 1);
    }
}
