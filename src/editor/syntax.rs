//! Resaltado de Markdown en el texto fuente, línea a línea e incremental.
//!
//! Dos niveles:
//! * **Estado de bloque** ([`BlockState`]): lo único que una línea hereda de
//!   las anteriores (dentro de un bloque de código, de fórmulas o del
//!   *front matter*). [`next_state`] solo mira el prefijo de cada línea, así
//!   que propagarlo por miles de líneas es barato; [`SyntaxCache`] lo guarda
//!   y lo invalida desde la primera línea editada.
//! * **Rachas de estilo** ([`highlight_line`]): el análisis en línea
//!   (énfasis, código, enlaces…) solo se hace para las líneas visibles.
//!
//! No es un parser CommonMark completo (eso lo hace `pulldown-cmark` para la
//! vista previa): es un lexer tolerante pensado para colorear mientras se
//! escribe, donde el texto está a medias casi siempre.

use std::ops::Range;

use super::buffer::Buffer;

/// Estilo de una racha de texto: banderas combinables más el nivel de
/// encabezado (0 = ninguno) en los bits altos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Style(u32);

impl Style {
    pub const PLAIN: Self = Self(0);
    /// Caracteres de sintaxis (`**`, `#`, `[`, `](url)`…): se atenúan.
    pub const MARKUP: Self = Self(1 << 0);
    pub const STRONG: Self = Self(1 << 1);
    pub const EMPHASIS: Self = Self(1 << 2);
    pub const STRIKE: Self = Self(1 << 3);
    pub const HIGHLIGHT: Self = Self(1 << 4);
    pub const CODE: Self = Self(1 << 5);
    pub const CODE_BLOCK: Self = Self(1 << 6);
    pub const LINK: Self = Self(1 << 7);
    pub const URL: Self = Self(1 << 8);
    pub const WIKILINK: Self = Self(1 << 9);
    pub const TAG: Self = Self(1 << 10);
    pub const QUOTE: Self = Self(1 << 11);
    pub const LIST_MARKER: Self = Self(1 << 12);
    pub const TASK: Self = Self(1 << 13);
    pub const TASK_DONE: Self = Self(1 << 14);
    pub const RULE: Self = Self(1 << 15);
    pub const MATH: Self = Self(1 << 16);
    pub const FRONT_MATTER: Self = Self(1 << 17);
    pub const FRONT_MATTER_KEY: Self = Self(1 << 18);
    pub const COMMENT: Self = Self(1 << 19);
    pub const TABLE: Self = Self(1 << 20);
    pub const FENCE: Self = Self(1 << 21);

    const HEADING_SHIFT: u32 = 24;

    pub fn heading(level: u8) -> Self {
        Self(u32::from(level.min(6)) << Self::HEADING_SHIFT)
    }

    pub fn heading_level(self) -> u8 {
        ((self.0 >> Self::HEADING_SHIFT) & 0x7) as u8
    }

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }
}

impl std::ops::BitOr for Style {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for Style {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// Racha de texto con un estilo; `range` en bytes dentro de la línea.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub range: Range<usize>,
    pub style: Style,
}

/// Contexto de bloque al empezar una línea.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlockState {
    #[default]
    Normal,
    /// Dentro del bloque YAML inicial delimitado por `---`.
    FrontMatter,
    /// Dentro de un bloque de código cercado por `marker` repetido `len` veces.
    Fence { marker: u8, len: u8 },
    /// Dentro de un bloque `$$ … $$`.
    Math,
}

/// Estado al empezar la línea siguiente a `line`.
pub fn next_state(line: &str, state: BlockState, first_line: bool) -> BlockState {
    match state {
        BlockState::Normal => {
            if first_line && line.trim_end() == "---" {
                BlockState::FrontMatter
            } else if let Some((marker, len)) = fence_open(line) {
                BlockState::Fence { marker, len }
            } else if math_opens(line) {
                BlockState::Math
            } else {
                BlockState::Normal
            }
        }
        BlockState::FrontMatter => {
            if matches!(line.trim_end(), "---" | "...") {
                BlockState::Normal
            } else {
                state
            }
        }
        BlockState::Fence { marker, len } => {
            if fence_closes(line, marker, len) {
                BlockState::Normal
            } else {
                state
            }
        }
        BlockState::Math => {
            if line.trim_end().ends_with("$$") {
                BlockState::Normal
            } else {
                state
            }
        }
    }
}

/// Sangría de hasta 3 espacios permitida antes de una valla de código.
fn strip_indent(line: &str) -> Option<&str> {
    let trimmed = line.trim_start_matches(' ');
    (line.len() - trimmed.len() <= 3).then_some(trimmed)
}

fn fence_open(line: &str) -> Option<(u8, u8)> {
    let rest = strip_indent(line)?;
    let marker = *rest.as_bytes().first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let len = rest.bytes().take_while(|b| *b == marker).count();
    if len < 3 {
        return None;
    }
    // En vallas de acentos graves, la etiqueta de lenguaje no puede contener `.
    if marker == b'`' && rest[len..].contains('`') {
        return None;
    }
    Some((marker, len.min(255) as u8))
}

fn fence_closes(line: &str, marker: u8, len: u8) -> bool {
    let Some(rest) = strip_indent(line) else {
        return false;
    };
    let rest = rest.trim_end();
    let run = rest.bytes().take_while(|b| *b == marker).count();
    run >= usize::from(len) && run == rest.len()
}

fn math_opens(line: &str) -> bool {
    let t = line.trim();
    t == "$$" || (t.starts_with("$$") && !(t.len() > 4 && t.ends_with("$$")))
}

/// Estados de bloque por línea, válidos hasta `states.len()`.
#[derive(Debug, Default, Clone)]
pub struct SyntaxCache {
    /// `states[i]` = estado al empezar la línea `i`.
    states: Vec<BlockState>,
}

impl SyntaxCache {
    /// Invalida desde la línea `line` (una edición en ella puede cambiar el
    /// estado de todas las siguientes).
    pub fn invalidate_from(&mut self, line: usize) {
        self.states.truncate(line + 1);
    }

    pub fn clear(&mut self) {
        self.states.clear();
    }

    /// Estado al empezar `line`, calculando lo que falte desde la última
    /// línea válida.
    pub fn state_at(&mut self, buf: &Buffer, line: usize) -> BlockState {
        let line = line.min(buf.len_lines().saturating_sub(1));
        if self.states.is_empty() {
            self.states.push(BlockState::Normal);
        }
        // Recorrido secuencial con el iterador del rope: evita buscar cada
        // línea desde la raíz (importante al saltar al final de un archivo
        // grande).
        let from = self.states.len() - 1;
        let mut lines = buf.rope().lines_at(from);
        let mut owned = String::new();
        while self.states.len() <= line {
            let i = self.states.len() - 1;
            let Some(slice) = lines.next() else { break };
            let text = match slice.as_str() {
                Some(text) => text,
                None => {
                    owned.clear();
                    owned.extend(slice.chunks());
                    &owned
                }
            };
            let text = text.strip_suffix('\n').unwrap_or(text);
            let next = next_state(text, self.states[i], i == 0);
            self.states.push(next);
        }
        self.states[line.min(self.states.len() - 1)]
    }
}

/// Rachas de estilo de una línea (sin `\n`) que empieza en `state`.
pub fn highlight_line(line: &str, state: BlockState, first_line: bool) -> Vec<Run> {
    let mut styles = vec![Style::PLAIN; line.len()];
    let next = next_state(line, state, first_line);
    match (state, next) {
        (BlockState::Normal, BlockState::FrontMatter)
        | (BlockState::FrontMatter, BlockState::Normal) => {
            fill(
                &mut styles,
                0..line.len(),
                Style::FRONT_MATTER | Style::MARKUP,
            );
        }
        (BlockState::FrontMatter, _) => front_matter(line, &mut styles),
        (BlockState::Normal, BlockState::Fence { len, .. }) => {
            let indent = line.len() - line.trim_start().len();
            let markers = indent + usize::from(len);
            fill(&mut styles, 0..markers, Style::FENCE | Style::MARKUP);
            fill(&mut styles, markers..line.len(), Style::FENCE);
        }
        (BlockState::Fence { .. }, BlockState::Normal) => {
            fill(&mut styles, 0..line.len(), Style::FENCE | Style::MARKUP);
        }
        (BlockState::Fence { .. }, _) => fill(&mut styles, 0..line.len(), Style::CODE_BLOCK),
        (BlockState::Normal, BlockState::Math) | (BlockState::Math, BlockState::Normal) => {
            fill(&mut styles, 0..line.len(), Style::MATH);
            mark_all(line, "$$", &mut styles, Style::MARKUP);
        }
        (BlockState::Math, _) => fill(&mut styles, 0..line.len(), Style::MATH),
        (BlockState::Normal, _) => normal_line(line, &mut styles),
    }
    runs(line, &styles)
}

fn fill(styles: &mut [Style], range: Range<usize>, style: Style) {
    let end = range.end.min(styles.len());
    for s in &mut styles[range.start.min(end)..end] {
        *s |= style;
    }
}

fn mark_all(line: &str, needle: &str, styles: &mut [Style], style: Style) {
    for (i, _) in line.match_indices(needle) {
        fill(styles, i..i + needle.len(), style);
    }
}

fn front_matter(line: &str, styles: &mut [Style]) {
    fill(styles, 0..line.len(), Style::FRONT_MATTER);
    let trimmed = line.trim_start();
    if !trimmed.starts_with('-')
        && let Some(colon) = line.find(':')
    {
        fill(styles, 0..colon, Style::FRONT_MATTER_KEY);
    }
}

fn is_rule(rest: &str) -> bool {
    let compact: Vec<u8> = rest.bytes().filter(|b| *b != b' ' && *b != b'\t').collect();
    compact.len() >= 3
        && matches!(compact[0], b'-' | b'*' | b'_')
        && compact.iter().all(|b| *b == compact[0])
}

fn is_table_delimiter(rest: &str) -> bool {
    let t = rest.trim();
    t.contains('|')
        && t.contains('-')
        && t.bytes()
            .all(|b| matches!(b, b'|' | b'-' | b':' | b' ' | b'\t'))
}

fn normal_line(line: &str, styles: &mut [Style]) {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut base = Style::PLAIN;
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    // Citas, posiblemente anidadas («> > texto»).
    while i < bytes.len() && bytes[i] == b'>' {
        styles[i] |= Style::MARKUP | Style::QUOTE;
        base |= Style::QUOTE;
        i += 1;
        while i < bytes.len() && bytes[i] == b' ' {
            styles[i] |= Style::QUOTE;
            i += 1;
        }
    }
    let rest = &line[i..];
    if is_rule(rest) {
        fill(styles, i..line.len(), base | Style::RULE | Style::MARKUP);
        return;
    }
    if is_table_delimiter(rest) {
        fill(styles, i..line.len(), base | Style::TABLE | Style::MARKUP);
        return;
    }
    let hashes = rest.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) && matches!(bytes.get(i + hashes), None | Some(b' ' | b'\t')) {
        let heading = Style::heading(hashes as u8);
        fill(styles, i..i + hashes, Style::MARKUP | heading);
        base |= heading;
        i += hashes;
    } else if let Some(marker_len) = list_marker(rest) {
        fill(styles, i..i + marker_len, base | Style::LIST_MARKER);
        i += marker_len;
        if let Some((task_len, done)) = task_marker(&line[i..]) {
            fill(styles, i..i + task_len, base | Style::TASK);
            if done {
                base |= Style::TASK_DONE;
            }
            i += task_len;
        }
    }
    fill(styles, i..line.len(), base);
    inline(line, i..line.len(), styles);
    if rest.trim_start().starts_with('|') {
        for (j, b) in bytes.iter().enumerate().skip(i) {
            if *b == b'|' && !styles[j].intersects(Style::CODE | Style::MATH) {
                styles[j] |= Style::MARKUP | Style::TABLE;
            }
        }
    }
}

/// Longitud del marcador de lista (incluido el espacio), si lo hay.
pub fn list_marker(rest: &str) -> Option<usize> {
    let b = rest.as_bytes();
    match b.first()? {
        b'-' | b'*' | b'+' => matches!(b.get(1), Some(b' ' | b'\t')).then_some(2),
        b'0'..=b'9' => {
            let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
            (digits <= 9
                && matches!(b.get(digits), Some(b'.' | b')'))
                && matches!(b.get(digits + 1), Some(b' ' | b'\t')))
            .then_some(digits + 2)
        }
        _ => None,
    }
}

/// `[ ] ` o `[x] ` tras el marcador de lista: (longitud, completada).
pub fn task_marker(rest: &str) -> Option<(usize, bool)> {
    let mut chars = rest.chars();
    if chars.next()? != '[' {
        return None;
    }
    let mark = chars.next()?;
    if chars.next()? != ']' || !matches!(chars.next(), None | Some(' ' | '\t')) {
        return None;
    }
    let len = 2 + mark.len_utf8() + usize::from(rest.len() > 2 + mark.len_utf8());
    Some((len, mark != ' '))
}

#[derive(Debug)]
struct Delim {
    ch: u8,
    pos: usize,
    len: usize,
    /// Caracteres aún sin emparejar (los de apertura se consumen por la
    /// derecha y los de cierre por la izquierda).
    open_left: usize,
    close_used: usize,
    can_open: bool,
    can_close: bool,
}

fn char_before(line: &str, pos: usize) -> Option<char> {
    line[..pos].chars().next_back()
}

fn char_after(line: &str, pos: usize) -> Option<char> {
    line.get(pos..).and_then(|s| s.chars().next())
}

/// Análisis en línea de `range` (bytes). Recursivo para el texto de los
/// enlaces, que puede llevar énfasis.
fn inline(line: &str, range: Range<usize>, styles: &mut [Style]) {
    let bytes = line.as_bytes();
    let end = range.end;
    let mut pos = range.start;
    let mut delims: Vec<Delim> = Vec::new();
    while pos < end {
        let b = bytes[pos];
        match b {
            b'\\'
                if bytes.get(pos + 1).is_some_and(|c| c.is_ascii_punctuation())
                    && pos + 1 < end =>
            {
                styles[pos] |= Style::MARKUP;
                pos += 2;
            }
            b'`' => {
                let n = run_len(bytes, pos, b'`', end);
                match find_backtick_close(bytes, pos + n, n, end) {
                    Some(close) => {
                        fill(styles, pos..pos + n, Style::CODE | Style::MARKUP);
                        fill(styles, pos + n..close, Style::CODE);
                        fill(styles, close..close + n, Style::CODE | Style::MARKUP);
                        pos = close + n;
                    }
                    None => pos += n,
                }
            }
            b'$' => match inline_math(line, pos, end) {
                Some(close) => {
                    fill(styles, pos..close, Style::MATH);
                    let delim = if bytes.get(pos + 1) == Some(&b'$') {
                        2
                    } else {
                        1
                    };
                    fill(styles, pos..pos + delim, Style::MARKUP);
                    fill(styles, close - delim..close, Style::MARKUP);
                    pos = close;
                }
                None => pos += 1,
            },
            b'!' | b'[' => {
                let embed = b == b'!';
                let open = if embed { pos + 1 } else { pos };
                if bytes.get(open) != Some(&b'[') {
                    pos += 1;
                    continue;
                }
                if bytes.get(open + 1) == Some(&b'[') {
                    if let Some(close) = find(line, open + 2, end, "]]") {
                        fill(styles, pos..close + 2, Style::WIKILINK);
                        fill(styles, pos..open + 2, Style::MARKUP);
                        fill(styles, close..close + 2, Style::MARKUP);
                        pos = close + 2;
                        continue;
                    }
                } else if let Some(text_end) = matching(bytes, open, end, b'[', b']') {
                    if bytes.get(open + 1) == Some(&b'^') {
                        fill(styles, pos..text_end + 1, Style::LINK | Style::MARKUP);
                        pos = text_end + 1;
                        continue;
                    }
                    if bytes.get(text_end + 1) == Some(&b'(')
                        && let Some(url_end) = matching(bytes, text_end + 1, end, b'(', b')')
                    {
                        fill(styles, pos..open + 1, Style::LINK | Style::MARKUP);
                        fill(styles, open + 1..text_end, Style::LINK);
                        inline(line, open + 1..text_end, styles);
                        fill(styles, text_end..url_end + 1, Style::URL | Style::MARKUP);
                        pos = url_end + 1;
                        continue;
                    }
                }
                pos = open + 1;
            }
            b'<' => {
                if line[pos..end].starts_with("<!--")
                    && let Some(close) = find(line, pos + 4, end, "-->")
                {
                    fill(styles, pos..close + 3, Style::COMMENT);
                    pos = close + 3;
                } else if (line[pos + 1..end].starts_with("http://")
                    || line[pos + 1..end].starts_with("https://"))
                    && let Some(close) = find(line, pos + 1, end, ">")
                {
                    fill(styles, pos..close + 1, Style::URL);
                    pos = close + 1;
                } else {
                    pos += 1;
                }
            }
            b'%' if bytes.get(pos + 1) == Some(&b'%') => match find(line, pos + 2, end, "%%") {
                Some(close) => {
                    fill(styles, pos..close + 2, Style::COMMENT);
                    pos = close + 2;
                }
                None => pos += 2,
            },
            b'h' if at_word_start(line, pos)
                && (line[pos..end].starts_with("http://")
                    || line[pos..end].starts_with("https://")) =>
            {
                let url_end = bare_url_end(line, pos, end);
                fill(styles, pos..url_end, Style::URL);
                pos = url_end;
            }
            b'#' if at_word_start(line, pos) => {
                let tag_end = tag_end(line, pos + 1, end);
                if tag_end > pos + 1 && !line[pos + 1..tag_end].bytes().all(|c| c.is_ascii_digit())
                {
                    fill(styles, pos..tag_end, Style::TAG);
                    pos = tag_end;
                } else {
                    pos += 1;
                }
            }
            b'*' | b'_' | b'~' | b'=' => {
                let n = run_len(bytes, pos, b, end);
                if (b == b'~' || b == b'=') && n != 2 {
                    pos += n;
                    continue;
                }
                let before = char_before(line, pos);
                let after = (pos + n < end).then(|| char_after(line, pos + n)).flatten();
                let left = after.is_some_and(|c| !c.is_whitespace());
                let right = before.is_some_and(|c| !c.is_whitespace()) && pos > range.start;
                let (can_open, can_close) = if b == b'_' {
                    (
                        left && !(right && before.is_some_and(char::is_alphanumeric)),
                        right && !(left && after.is_some_and(char::is_alphanumeric)),
                    )
                } else {
                    (left, right)
                };
                delims.push(Delim {
                    ch: b,
                    pos,
                    len: n,
                    open_left: n,
                    close_used: 0,
                    can_open,
                    can_close,
                });
                pos += n;
            }
            _ => pos += utf8_len(b),
        }
    }
    match_emphasis(&mut delims, styles);
}

fn utf8_len(first: u8) -> usize {
    match first {
        0xF0..=0xFF => 4,
        0xE0..=0xEF => 3,
        0xC0..=0xDF => 2,
        _ => 1,
    }
}

fn run_len(bytes: &[u8], pos: usize, b: u8, end: usize) -> usize {
    bytes[pos..end].iter().take_while(|c| **c == b).count()
}

fn find(line: &str, from: usize, end: usize, needle: &str) -> Option<usize> {
    line.get(from..end)?.find(needle).map(|i| from + i)
}

fn find_backtick_close(bytes: &[u8], from: usize, n: usize, end: usize) -> Option<usize> {
    let mut i = from;
    while i < end {
        if bytes[i] == b'`' {
            let run = run_len(bytes, i, b'`', end);
            if run == n {
                return Some(i);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

/// Cierre (excluido) de `$x$` o `$$x$$` que empieza en `pos`.
fn inline_math(line: &str, pos: usize, end: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    let delim = if bytes.get(pos + 1) == Some(&b'$') {
        2
    } else {
        1
    };
    let first = *bytes.get(pos + delim)?;
    if first == b' ' || first == b'$' {
        return None;
    }
    let needle = if delim == 2 { "$$" } else { "$" };
    let mut from = pos + delim;
    while let Some(close) = find(line, from, end, needle) {
        let before_ok = bytes[close - 1] != b' ';
        let after_ok = delim == 2 || !bytes.get(close + 1).is_some_and(u8::is_ascii_digit);
        if before_ok && after_ok && close > pos + delim {
            return Some(close + delim);
        }
        from = close + 1;
    }
    None
}

/// Posición del cierre que equilibra la apertura en `open`.
fn matching(bytes: &[u8], open: usize, end: usize, open_b: u8, close_b: u8) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open;
    while i < end {
        match bytes[i] {
            b'\\' => i += 1,
            c if c == open_b => depth += 1,
            c if c == close_b => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn at_word_start(line: &str, pos: usize) -> bool {
    char_before(line, pos).is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '[' | '"' | '\''))
}

fn bare_url_end(line: &str, pos: usize, end: usize) -> usize {
    let mut url_end = line[pos..end]
        .find(char::is_whitespace)
        .map_or(end, |i| pos + i);
    // La puntuación final suele ser de la frase, no de la URL.
    while url_end > pos
        && matches!(
            line.as_bytes()[url_end - 1],
            b'.' | b',' | b';' | b':' | b')' | b'!' | b'?'
        )
    {
        url_end -= 1;
    }
    url_end
}

/// Fin de una etiqueta `#tag`, `#area/sub-tema`.
fn tag_end(line: &str, from: usize, end: usize) -> usize {
    line[from..end]
        .char_indices()
        .find(|(_, c)| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '/')))
        .map_or(end, |(i, _)| from + i)
}

/// Empareja delimitadores de énfasis (simplificación de las reglas de
/// CommonMark: suficiente para colorear, sin pretender ser exacta).
fn match_emphasis(delims: &mut [Delim], styles: &mut [Style]) {
    let mut openers: Vec<usize> = Vec::new();
    for d in 0..delims.len() {
        if delims[d].can_close {
            while delims[d].close_used < delims[d].len {
                let Some(slot) = openers
                    .iter()
                    .rposition(|&o| delims[o].ch == delims[d].ch && delims[o].open_left > 0)
                else {
                    break;
                };
                let o = openers[slot];
                let close_left = delims[d].len - delims[d].close_used;
                let (used, style) = match delims[d].ch {
                    b'~' => (2, Style::STRIKE),
                    b'=' => (2, Style::HIGHLIGHT),
                    _ if delims[o].open_left >= 2 && close_left >= 2 => (2, Style::STRONG),
                    _ => (1, Style::EMPHASIS),
                };
                if used > delims[o].open_left || used > close_left {
                    break;
                }
                let open_end = delims[o].pos + delims[o].open_left;
                let close_start = delims[d].pos + delims[d].close_used;
                fill(styles, open_end - used..open_end, style | Style::MARKUP);
                fill(styles, open_end..close_start, style);
                fill(
                    styles,
                    close_start..close_start + used,
                    style | Style::MARKUP,
                );
                delims[o].open_left -= used;
                delims[d].close_used += used;
                // Los abridores entre ambos quedan sin pareja.
                openers.truncate(slot + 1);
                if delims[o].open_left == 0 {
                    openers.pop();
                }
            }
        }
        if delims[d].can_open && delims[d].close_used == 0 {
            openers.push(d);
        }
    }
}

/// Agrupa estilos por byte en rachas, cortando solo en límites de carácter.
fn runs(line: &str, styles: &[Style]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for (i, c) in line.char_indices() {
        let end = i + c.len_utf8();
        match out.last_mut() {
            Some(last) if last.style == styles[i] => last.range.end = end,
            _ => out.push(Run {
                range: i..end,
                style: styles[i],
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Texto de cada racha que contiene `style`.
    fn styled(line: &str, style: Style) -> Vec<&str> {
        highlight_line(line, BlockState::Normal, false)
            .into_iter()
            .filter(|r| r.style.contains(style))
            .map(|r| &line[r.range])
            .collect()
    }

    #[test]
    fn runs_cover_the_whole_line() {
        let line = "Texto **fuerte** y _énfasis_ con `código` 🎉";
        let runs = highlight_line(line, BlockState::Normal, false);
        assert_eq!(runs.first().unwrap().range.start, 0);
        assert_eq!(runs.last().unwrap().range.end, line.len());
        for w in runs.windows(2) {
            assert_eq!(w[0].range.end, w[1].range.start);
            assert_ne!(w[0].style, w[1].style);
        }
    }

    #[test]
    fn emphasis_and_code() {
        assert_eq!(styled("a **b** c", Style::STRONG), ["**", "b", "**"]);
        assert_eq!(styled("a *b* c", Style::EMPHASIS), ["*", "b", "*"]);
        assert_eq!(styled("***ambos***", Style::STRONG).concat(), "**ambos**");
        assert_eq!(
            styled("***ambos***", Style::EMPHASIS).concat(),
            "***ambos***"
        );
        assert_eq!(styled("~~no~~", Style::STRIKE).concat(), "~~no~~");
        assert_eq!(styled("==ojo==", Style::HIGHLIGHT).concat(), "==ojo==");
        assert!(
            styled("2 * 3 * 4", Style::EMPHASIS).is_empty(),
            "espacios a ambos lados"
        );
        assert!(
            styled("snake_case_name", Style::EMPHASIS).is_empty(),
            "_ dentro de palabra"
        );
        assert_eq!(styled("x `**no**` y", Style::CODE).concat(), "`**no**`");
        assert!(styled("x `**no**` y", Style::STRONG).is_empty());
    }

    #[test]
    fn block_prefixes() {
        assert_eq!(
            highlight_line("## Título", BlockState::Normal, false)[0]
                .style
                .heading_level(),
            2
        );
        assert!(styled("#sin-espacio", Style::heading(1)).is_empty());
        assert_eq!(styled("#sin-espacio", Style::TAG).concat(), "#sin-espacio");
        assert_eq!(styled("- [x] hecho", Style::TASK).concat(), "[x] ");
        assert_eq!(styled("- [x] hecho", Style::TASK_DONE).concat(), "hecho");
        assert_eq!(styled("12. paso", Style::LIST_MARKER).concat(), "12. ");
        assert_eq!(styled("> cita", Style::QUOTE).concat(), "> cita");
        assert_eq!(styled("---", Style::RULE).concat(), "---");
        assert_eq!(styled("| a | b |", Style::TABLE).concat(), "|||");
        assert_eq!(styled("|---|:-:|", Style::TABLE).concat(), "|---|:-:|");
    }

    #[test]
    fn links_tags_and_math() {
        let line = "Ver [**doc**](https://x.org) y [[Nota|alias]] #tema/sub $x^2$";
        assert_eq!(styled(line, Style::URL).concat(), "](https://x.org)");
        assert_eq!(styled(line, Style::STRONG).concat(), "**doc**");
        assert_eq!(styled(line, Style::WIKILINK).concat(), "[[Nota|alias]]");
        assert_eq!(styled(line, Style::TAG).concat(), "#tema/sub");
        assert_eq!(styled(line, Style::MATH).concat(), "$x^2$");
        assert_eq!(
            styled("cuesta $5 y $6", Style::MATH).concat(),
            "",
            "no son fórmulas"
        );
        assert_eq!(
            styled("ir a https://a.b/c.", Style::URL).concat(),
            "https://a.b/c"
        );
        assert_eq!(
            styled("#123", Style::TAG).concat(),
            "",
            "solo dígitos no es etiqueta"
        );
    }

    #[test]
    fn block_states() {
        let lines = [
            "---",
            "tags: [a]",
            "---",
            "```rust",
            "let x = 1;",
            "```",
            "$$",
            "x",
            "$$",
            "fin",
        ];
        let mut state = BlockState::Normal;
        let mut states = Vec::new();
        for (i, l) in lines.iter().enumerate() {
            states.push(state);
            state = next_state(l, state, i == 0);
        }
        assert_eq!(states[1], BlockState::FrontMatter);
        assert_eq!(states[3], BlockState::Normal);
        assert_eq!(
            states[4],
            BlockState::Fence {
                marker: b'`',
                len: 3
            }
        );
        assert_eq!(states[6], BlockState::Normal);
        assert_eq!(states[7], BlockState::Math);
        assert_eq!(states[9], BlockState::Normal);
        let code = highlight_line(
            "let **x**",
            BlockState::Fence {
                marker: b'`',
                len: 3,
            },
            false,
        );
        assert_eq!(code.len(), 1);
        assert!(code[0].style.contains(Style::CODE_BLOCK));
        let key = highlight_line("tags: [a]", BlockState::FrontMatter, false);
        assert_eq!(&"tags: [a]"[key[0].range.clone()], "tags");
    }

    #[test]
    fn cache_propagates_and_invalidates() {
        let mut buf = Buffer::new("a\n```\ncode\n```\nb");
        let mut cache = SyntaxCache::default();
        assert_eq!(
            cache.state_at(&buf, 2),
            BlockState::Fence {
                marker: b'`',
                len: 3
            }
        );
        assert_eq!(cache.state_at(&buf, 4), BlockState::Normal);
        // Borrar la valla de cierre deja el resto dentro del bloque.
        let (_, splice) = buf.replace(11..15, "");
        cache.invalidate_from(splice.line);
        assert_eq!(buf.line_text(3), "b");
        assert_eq!(
            cache.state_at(&buf, 3),
            BlockState::Fence {
                marker: b'`',
                len: 3
            }
        );
    }
}
