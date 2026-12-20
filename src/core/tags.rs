//! Etiquetas: `#rust`, `#proyecto/activo`.
//!
//! Una etiqueta empieza por `#` al principio del texto o tras un espacio y
//! sigue con letras, números, `_`, `-` o `/`; debe contener al menos una
//! letra (`#2024` no es etiqueta, como en Obsidian). Las etiquetas no
//! distinguen mayúsculas: [`tag_key`] da la forma con la que se agrupan.

/// Primera `#etiqueta` de `text`: (posición del `#`, longitud en bytes con `#`).
pub fn find_tag(text: &str) -> Option<(usize, usize)> {
    let mut prev: Option<char> = None;
    for (i, c) in text.char_indices() {
        if c == '#' && prev.is_none_or(char::is_whitespace) {
            let body: usize = text[i + 1..]
                .chars()
                .take_while(|c| is_tag_char(*c))
                .map(char::len_utf8)
                .sum();
            let name = text[i + 1..i + 1 + body].trim_end_matches('/');
            if name.chars().any(char::is_alphabetic) {
                return Some((i, name.len() + 1));
            }
        }
        prev = Some(c);
    }
    None
}

/// Todas las etiquetas de `text`, sin `#`.
pub fn tags_in(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let (at, len) = find_tag(rest)?;
        let tag = &rest[at + 1..at + len];
        rest = &rest[at + len..];
        Some(tag)
    })
}

pub fn is_tag_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '/')
}

/// Normaliza una etiqueta escrita por el usuario o en el frontmatter
/// (`#Rust`, ` rust `) a su nombre sin `#`. `None` si no es válida.
pub fn clean_tag(raw: &str) -> Option<&str> {
    let tag = raw.trim().trim_start_matches('#').trim_matches('/');
    (!tag.is_empty() && tag.chars().all(is_tag_char) && tag.chars().any(char::is_alphabetic))
        .then_some(tag)
}

/// Clave de agrupación: sin distinguir mayúsculas.
pub fn tag_key(tag: &str) -> String {
    tag.to_lowercase()
}

/// ¿`tag` es `parent` o una etiqueta anidada bajo él (`a/b` bajo `a`)?
/// Ambos deben ser claves ([`tag_key`]).
pub fn tag_matches(tag: &str, parent: &str) -> bool {
    tag == parent
        || tag
            .strip_prefix(parent)
            .is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection() {
        let found: Vec<_> =
            tags_in("#rust y #ideas/activas, no c#sharp ni #2024 ni # x #a-b_c/").collect();
        assert_eq!(found, ["rust", "ideas/activas", "a-b_c"]);
        assert_eq!(find_tag("x #año"), Some((2, 5)));
    }

    #[test]
    fn cleaning_and_hierarchy() {
        assert_eq!(clean_tag(" #Rust "), Some("Rust"));
        assert_eq!(clean_tag("a b"), None);
        assert_eq!(clean_tag("123"), None);
        assert!(tag_matches("proyecto/activo", "proyecto"));
        assert!(!tag_matches("proyectos", "proyecto"));
        assert_eq!(tag_key("Rust"), "rust");
    }
}
