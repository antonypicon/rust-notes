//! Coincidencia difusa por subsecuencia para la paleta de comandos y el
//! selector rápido de notas. Sin asignaciones por candidato.

/// Devuelve una puntuación (mayor es mejor) si todos los caracteres de
/// `query` aparecen en orden en `candidate`, sin distinguir mayúsculas ni
/// acentos frecuentes. Premia coincidencias consecutivas, al inicio de palabra
/// y al principio del texto.
pub fn score(query: &str, candidate: &str) -> Option<i32> {
    let mut query_chars = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(fold)
        .peekable();
    if query_chars.peek().is_none() {
        return Some(0);
    }
    let mut total = 0;
    let mut prev_matched = false;
    let mut prev_char: Option<char> = None;
    let mut first_match: Option<usize> = None;
    for (i, c) in candidate.chars().enumerate() {
        let Some(&wanted) = query_chars.peek() else {
            break;
        };
        let folded = fold(c);
        if folded == wanted {
            query_chars.next();
            first_match.get_or_insert(i);
            let word_start = prev_char.is_none_or(|p| !p.is_alphanumeric());
            total += 1 + if prev_matched { 5 } else { 0 } + if word_start { 8 } else { 0 };
            prev_matched = true;
        } else {
            prev_matched = false;
        }
        prev_char = Some(c);
    }
    if query_chars.peek().is_some() {
        return None;
    }
    let first = first_match.unwrap_or(0) as i32;
    let length_penalty = candidate.chars().count() as i32 / 8;
    Some(total * 4 - first - length_penalty)
}

/// Minúsculas y vocales sin tilde: «Índice» casa con «indice».
fn fold(c: char) -> char {
    let lower = c.to_lowercase().next().unwrap_or(c);
    match lower {
        'á' | 'à' | 'ä' | 'â' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_subsequences_ignoring_case_and_accents() {
        assert!(score("indc", "Índice").is_some());
        assert!(score("pa", "Proyecto A").is_some());
        assert!(score("zz", "Proyecto A").is_none());
        assert_eq!(score("", "x"), Some(0));
    }

    #[test]
    fn ranks_prefix_and_word_starts_higher() {
        let s = |q, c| score(q, c).unwrap();
        assert!(s("nue", "Nueva nota") > s("nue", "Abrir menú en nueva"));
        assert!(s("nn", "Nueva nota") > s("nn", "Inicio nnn"));
        assert!(s("guar", "Guardar") > s("guar", "Guardar todas las notas abiertas"));
    }
}
