//! Comandos de edición y su traducción a ediciones concretas.
//!
//! Cada comando que modifica el texto se resuelve aquí en un [`Plan`]
//! (sustituciones en coordenadas del texto original + selección final) a
//! partir del buffer y la selección, sin estado mutable. El [`super::Editor`]
//! aplica el plan, lo registra en el historial y actualiza sus cachés.

use std::ops::Range;

use super::buffer::{Buffer, normalize_newlines};
use super::history::EditKind;
use super::selection::{Selection, word_at, word_left, word_right};
use super::syntax::{list_marker, task_marker};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    /// Primero al inicio del contenido (tras la sangría y el marcador de
    /// lista); si ya está ahí, a la columna 0.
    LineStart,
    LineEnd,
    /// Línea lógica anterior/siguiente conservando la columna. La vista, que
    /// conoce el ajuste de línea, usa [`EditorCommand::Select`] para moverse
    /// por filas visuales.
    LineUp,
    LineDown,
    DocStart,
    DocEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineFormat {
    Bold,
    Italic,
    Strike,
    Code,
    Highlight,
}

impl InlineFormat {
    pub fn marker(self) -> &'static str {
        match self {
            Self::Bold => "**",
            Self::Italic => "*",
            Self::Strike => "~~",
            Self::Code => "`",
            Self::Highlight => "==",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorCommand {
    /// Texto tecleado: sustituye la selección y se agrupa al deshacer.
    Insert(String),
    /// Texto pegado: sustituye la selección; no se agrupa.
    Paste(String),
    /// Intro con continuación de listas, tareas y citas.
    Newline,
    Backspace,
    Delete,
    DeleteWordBackward,
    DeleteWordForward,
    /// Elimina la selección (el texto ya se copió al portapapeles).
    Cut,
    Move {
        motion: Motion,
        extend: bool,
    },
    Select(Selection),
    SelectAll,
    SelectWordAt(usize),
    SelectLineAt(usize),
    Undo,
    Redo,
    Indent,
    Outdent,
    ToggleFormat(InlineFormat),
    InsertLink,
    /// Marca o desmarca la tarea de las líneas seleccionadas (o la crea).
    ToggleTask,
    /// Marca o desmarca la tarea de una línea concreta (vista previa).
    ToggleTaskAt(usize),
    FindNext,
    FindPrevious,
    ReplaceCurrent,
    ReplaceAll,
    /// Sustituciones calculadas fuera del editor (propiedades, enlaces tras
    /// renombrar): rangos en caracteres, ordenados y sin solaparse. Se
    /// deshacen de una vez.
    ReplaceRanges(Vec<(Range<usize>, String)>),
}

/// Ediciones a aplicar: rangos del texto original, ordenados y sin solaparse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub edits: Vec<(Range<usize>, String)>,
    pub selection: Selection,
    pub kind: EditKind,
}

impl Plan {
    fn single(range: Range<usize>, text: String, kind: EditKind) -> Self {
        let caret = range.start + text.chars().count();
        Self {
            edits: vec![(range, text)],
            selection: Selection::caret(caret),
            kind,
        }
    }

    /// Plan con varias ediciones; la selección se traslada a través de ellas.
    fn mapped(edits: Vec<(Range<usize>, String)>, sel: Selection) -> Option<Self> {
        if edits.is_empty() {
            return None;
        }
        let selection = Selection::new(map_pos(sel.anchor, &edits), map_pos(sel.head, &edits));
        Some(Self {
            edits,
            selection,
            kind: EditKind::Other,
        })
    }
}

/// Traslada una posición a través de ediciones ordenadas.
pub fn map_pos(pos: usize, edits: &[(Range<usize>, String)]) -> usize {
    let mut delta: isize = 0;
    for (range, text) in edits {
        let len = text.chars().count();
        if range.end <= pos {
            delta += len as isize - range.len() as isize;
        } else if range.start < pos {
            // Dentro de lo eliminado: al principio de lo insertado.
            return (range.start as isize + delta) as usize;
        } else {
            break;
        }
    }
    (pos as isize + delta).max(0) as usize
}

/// Prefijo estructural de una línea (en caracteres).
#[derive(Debug, Clone, PartialEq, Eq)]
struct LinePrefix {
    /// Fin de sangría + marcadores de cita.
    lead: usize,
    /// Texto de sangría y cita, para repetirlo en la línea siguiente.
    lead_text: String,
    /// Marcador de lista (sin la tarea).
    marker: Option<Range<usize>>,
    marker_text: String,
    /// Posición del carácter de marca de tarea (`[x]` → la `x`) y si está hecha.
    task: Option<(usize, bool)>,
    /// Donde empieza el contenido.
    content: usize,
}

fn chars_in(s: &str, bytes: usize) -> usize {
    s[..bytes].chars().count()
}

fn analyze(line: &str) -> LinePrefix {
    let bytes = line.as_bytes();
    let mut i = 0;
    loop {
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
        if bytes.get(i) == Some(&b'>') {
            i += 1;
            if bytes.get(i) == Some(&b' ') {
                i += 1;
            }
            continue;
        }
        break;
    }
    let lead = i;
    let mut prefix = LinePrefix {
        lead: chars_in(line, lead),
        lead_text: line[..lead].to_owned(),
        marker: None,
        marker_text: String::new(),
        task: None,
        content: chars_in(line, lead),
    };
    if let Some(len) = list_marker(&line[lead..]) {
        prefix.marker = Some(prefix.lead..prefix.lead + len);
        prefix.marker_text = line[lead..lead + len].to_owned();
        let mut end = lead + len;
        if let Some((task_len, done)) = task_marker(&line[end..]) {
            prefix.task = Some((chars_in(line, end) + 1, done));
            end += task_len;
        }
        prefix.content = chars_in(line, end);
    }
    prefix
}

/// Marcador de la línea siguiente de una lista: el mismo, o el número +1.
fn next_marker(marker: &str) -> String {
    let digits: String = marker.chars().take_while(char::is_ascii_digit).collect();
    match digits.parse::<u64>() {
        Ok(n) if !digits.is_empty() => format!("{}{}", n + 1, &marker[digits.len()..]),
        _ => marker.to_owned(),
    }
}

pub fn replace_ranges(
    buf: &Buffer,
    sel: Selection,
    edits: Vec<(Range<usize>, String)>,
) -> Option<Plan> {
    let len = buf.len_chars();
    let ordered = edits.windows(2).all(|w| w[0].0.end <= w[1].0.start);
    if !ordered || edits.iter().any(|(r, _)| r.start > r.end || r.end > len) {
        tracing::warn!("ediciones externas fuera de rango: se ignoran");
        return None;
    }
    let edits = edits
        .into_iter()
        .map(|(r, text)| (r, normalize_newlines(&text).into_owned()))
        .collect();
    Plan::mapped(edits, sel)
}

pub fn insert(buf: &Buffer, sel: Selection, text: &str, kind: EditKind) -> Option<Plan> {
    let text = normalize_newlines(text).into_owned();
    if text.is_empty() && sel.is_empty() {
        return None;
    }
    Some(Plan::single(buf.clamp(sel.range()), text, kind))
}

pub fn newline(buf: &Buffer, sel: Selection) -> Plan {
    let line = buf.char_to_line(sel.start());
    let line_start = buf.line_to_char(line);
    let text = buf.line_text(line);
    let prefix = analyze(&text);
    let col = sel.start() - line_start;
    let line_len = buf.line(line).len_chars();
    let has_structure = prefix.marker.is_some() || prefix.lead_text.contains('>');
    if !has_structure || col < prefix.content {
        // Sin estructura (o con el cursor antes del contenido): mantiene la
        // sangría, útil en bloques de código.
        let indent: String = text
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .take(col)
            .collect();
        return Plan::single(sel.range(), format!("\n{indent}"), EditKind::Other);
    }
    if prefix.content == line_len && sel.is_empty() {
        // Elemento vacío: Intro termina la lista (o la cita).
        let keep = match prefix.marker {
            Some(_) => prefix.lead,
            None => text.chars().take_while(|c| *c == ' ' || *c == '\t').count(),
        };
        return Plan::single(
            line_start + keep..line_start + line_len,
            String::new(),
            EditKind::Other,
        );
    }
    let mut continuation = format!("\n{}", prefix.lead_text);
    if prefix.marker.is_some() {
        continuation.push_str(&next_marker(&prefix.marker_text));
        if prefix.task.is_some() {
            continuation.push_str("[ ] ");
        }
    }
    Plan::single(sel.range(), continuation, EditKind::Other)
}

pub fn backspace(buf: &Buffer, sel: Selection) -> Option<Plan> {
    if !sel.is_empty() {
        return Some(Plan::single(sel.range(), String::new(), EditKind::Other));
    }
    let caret = sel.head;
    if caret == 0 {
        return None;
    }
    let line = buf.char_to_line(caret);
    let line_start = buf.line_to_char(line);
    let prefix = analyze(&buf.line_text(line));
    if let Some(marker) = &prefix.marker
        && caret - line_start == prefix.content
    {
        // Justo tras «- » o «- [ ] »: quita el marcador y deja el texto.
        let start = line_start + marker.start;
        return Some(Plan::single(start..caret, String::new(), EditKind::Other));
    }
    Some(Plan::single(
        caret - 1..caret,
        String::new(),
        EditKind::Deleting,
    ))
}

pub fn delete_forward(buf: &Buffer, sel: Selection) -> Option<Plan> {
    if !sel.is_empty() {
        return Some(Plan::single(sel.range(), String::new(), EditKind::Other));
    }
    (sel.head < buf.len_chars())
        .then(|| Plan::single(sel.head..sel.head + 1, String::new(), EditKind::Deleting))
}

pub fn delete_word(buf: &Buffer, sel: Selection, forward: bool) -> Option<Plan> {
    if !sel.is_empty() {
        return Some(Plan::single(sel.range(), String::new(), EditKind::Other));
    }
    let range = if forward {
        sel.head..word_right(buf, sel.head)
    } else {
        word_left(buf, sel.head)..sel.head
    };
    (!range.is_empty()).then(|| Plan::single(range, String::new(), EditKind::Other))
}

/// Líneas afectadas por la selección. Una selección que acaba al principio
/// de una línea no incluye esa línea.
fn selected_lines(buf: &Buffer, sel: Selection) -> Range<usize> {
    let first = buf.char_to_line(sel.start());
    let mut last = buf.char_to_line(sel.end());
    if last > first && buf.line_to_char(last) == sel.end() {
        last -= 1;
    }
    first..last + 1
}

pub fn indent(buf: &Buffer, sel: Selection, outdent: bool) -> Option<Plan> {
    let lines = selected_lines(buf, sel);
    let single = lines.len() == 1;
    if !outdent && single && sel.is_empty() {
        let line = buf.line_text(lines.start);
        if analyze(&line).marker.is_none() {
            return Some(Plan::single(sel.range(), "\t".into(), EditKind::Other));
        }
    }
    let mut edits = Vec::new();
    for line in lines {
        let start = buf.line_to_char(line);
        if outdent {
            let text = buf.line_text(line);
            let remove = if text.starts_with('\t') {
                1
            } else {
                text.chars().take(4).take_while(|c| *c == ' ').count()
            };
            if remove > 0 {
                edits.push((start..start + remove, String::new()));
            }
        } else {
            edits.push((start..start, "\t".to_owned()));
        }
    }
    Plan::mapped(edits, sel)
}

pub fn toggle_format(buf: &Buffer, sel: Selection, format: InlineFormat) -> Plan {
    let m = format.marker();
    let k = m.chars().count();
    let r = sel.range();
    let before = r.start.checked_sub(k).map(|s| buf.slice(s..r.start));
    let after = buf.slice(r.end..r.end + k);
    // `*` dentro de `**…**` no es cursiva (salvo `***`).
    let italic_inside_bold = format == InlineFormat::Italic
        && r.start >= 2
        && buf.char(r.start - 2) == Some('*')
        && !(r.start >= 3 && buf.char(r.start - 3) == Some('*'));
    if before.as_deref() == Some(m) && after == m && !italic_inside_bold {
        let edits = vec![
            (r.start - k..r.start, String::new()),
            (r.end..r.end + k, String::new()),
        ];
        let selection = Selection::new(sel.anchor - k, sel.head - k);
        return Plan {
            edits,
            selection,
            kind: EditKind::Other,
        };
    }
    let selected = buf.slice(r.clone());
    let n = selected.chars().count();
    if n >= 2 * k && selected.starts_with(m) && selected.ends_with(m) {
        let edits = vec![
            (r.start..r.start + k, String::new()),
            (r.end - k..r.end, String::new()),
        ];
        return Plan {
            edits,
            selection: Selection::new(r.start, r.end - 2 * k),
            kind: EditKind::Other,
        };
    }
    Plan {
        edits: vec![
            (r.start..r.start, m.to_owned()),
            (r.end..r.end, m.to_owned()),
        ],
        selection: Selection::new(r.start + k, r.end + k),
        kind: EditKind::Other,
    }
}

pub fn insert_link(buf: &Buffer, sel: Selection) -> Plan {
    let r = sel.range();
    let selected = buf.slice(r.clone());
    let n = selected.chars().count();
    let (text, caret) = if selected.starts_with("http://") || selected.starts_with("https://") {
        (format!("[]({selected})"), r.start + 1)
    } else if selected.is_empty() {
        ("[]()".to_owned(), r.start + 1)
    } else {
        (format!("[{selected}]()"), r.start + n + 3)
    };
    Plan {
        edits: vec![(r, text)],
        selection: Selection::caret(caret),
        kind: EditKind::Other,
    }
}

pub fn toggle_task(buf: &Buffer, sel: Selection) -> Option<Plan> {
    let mut edits = Vec::new();
    for line in selected_lines(buf, sel) {
        let start = buf.line_to_char(line);
        let prefix = analyze(&buf.line_text(line));
        match (prefix.task, &prefix.marker) {
            (Some((mark, done)), _) => {
                let mark = start + mark;
                edits.push((mark..mark + 1, if done { " " } else { "x" }.to_owned()));
            }
            (None, Some(marker)) => {
                edits.push((start + marker.end..start + marker.end, "[ ] ".into()))
            }
            (None, None) => edits.push((start + prefix.lead..start + prefix.lead, "- [ ] ".into())),
        }
    }
    Plan::mapped(edits, sel)
}

pub fn toggle_task_at(buf: &Buffer, sel: Selection, line: usize) -> Option<Plan> {
    if line >= buf.len_lines() {
        return None;
    }
    let start = buf.line_to_char(line);
    let (mark, done) = analyze(&buf.line_text(line)).task?;
    let mark = start + mark;
    Plan::mapped(
        vec![(mark..mark + 1, if done { " " } else { "x" }.to_owned())],
        sel,
    )
}

/// Destino de un movimiento del cursor.
pub fn motion_target(buf: &Buffer, sel: Selection, motion: Motion, extend: bool) -> usize {
    let len = buf.len_chars();
    let head = sel.head.min(len);
    let line = buf.char_to_line(head);
    let line_start = buf.line_to_char(line);
    match motion {
        // Sin extender, ← y → colapsan la selección hacia su extremo.
        Motion::Left if !extend && !sel.is_empty() => sel.start(),
        Motion::Right if !extend && !sel.is_empty() => sel.end(),
        Motion::Left => head.saturating_sub(1),
        Motion::Right => (head + 1).min(len),
        Motion::WordLeft => word_left(buf, head),
        Motion::WordRight => word_right(buf, head),
        Motion::LineStart => {
            let text = buf.line_text(line);
            let prefix = analyze(&text);
            let content = if prefix.marker.is_some() {
                prefix.content
            } else {
                text.chars().take_while(|c| c.is_whitespace()).count()
            };
            if head == line_start + content {
                line_start
            } else {
                line_start + content
            }
        }
        Motion::LineEnd => line_start + buf.line(line).len_chars(),
        Motion::LineUp | Motion::LineDown => {
            let target = if motion == Motion::LineUp {
                if line == 0 {
                    return 0;
                }
                line - 1
            } else {
                if line + 1 >= buf.len_lines() {
                    return len;
                }
                line + 1
            };
            let col = head - line_start;
            buf.line_to_char(target) + col.min(buf.line(target).len_chars())
        }
        Motion::DocStart => 0,
        Motion::DocEnd => len,
    }
}

pub fn select_word(buf: &Buffer, pos: usize) -> Selection {
    let r = word_at(buf, pos);
    Selection::new(r.start, r.end)
}

pub fn select_line(buf: &Buffer, pos: usize) -> Selection {
    let line = buf.char_to_line(pos);
    let start = buf.line_to_char(line);
    let end = if line + 1 < buf.len_lines() {
        buf.line_to_char(line + 1)
    } else {
        buf.len_chars()
    };
    Selection::new(start, end)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Aplica un plan a una copia del texto y devuelve (texto, selección).
    fn run(text: &str, sel: Selection, plan: Option<Plan>) -> (String, Selection) {
        let mut buf = Buffer::new(text);
        let Some(plan) = plan else {
            return (text.to_owned(), sel);
        };
        for (range, t) in plan.edits.iter().rev() {
            buf.replace(range.clone(), t);
        }
        (buf.rope().to_string(), plan.selection)
    }

    fn at(
        text: &str,
        pos: usize,
        f: impl Fn(&Buffer, Selection) -> Option<Plan>,
    ) -> (String, usize) {
        let buf = Buffer::new(text);
        let (t, s) = run(text, Selection::caret(pos), f(&buf, Selection::caret(pos)));
        (t, s.head)
    }

    #[test]
    fn newline_continues_lists_tasks_and_quotes() {
        let nl = |b: &Buffer, s: Selection| Some(newline(b, s));
        assert_eq!(at("- uno", 5, nl), ("- uno\n- ".into(), 8));
        assert_eq!(at("  9. nueve", 10, nl), ("  9. nueve\n  10. ".into(), 17));
        assert_eq!(
            at("- [x] hecho", 11, nl),
            ("- [x] hecho\n- [ ] ".into(), 18)
        );
        assert_eq!(at("> cita", 6, nl), ("> cita\n> ".into(), 9));
        assert_eq!(at("    código", 10, nl), ("    código\n    ".into(), 15));
        assert_eq!(
            at("- ", 2, nl),
            ("".into(), 0),
            "Intro en elemento vacío termina la lista"
        );
        assert_eq!(at("  - [ ] ", 8, nl), ("  ".into(), 2));
        assert_eq!(
            at("- uno", 1, nl),
            ("-\n uno".into(), 2),
            "antes del contenido: salto normal"
        );
    }

    #[test]
    fn backspace_and_delete() {
        assert_eq!(at("abc", 2, backspace), ("ac".into(), 1));
        assert_eq!(
            at("- [ ] x", 6, backspace),
            ("x".into(), 0),
            "quita el marcador"
        );
        assert_eq!(at("abc", 0, backspace), ("abc".into(), 0));
        assert_eq!(at("abc", 3, delete_forward), ("abc".into(), 3));
        assert_eq!(
            at("hola mundo", 10, |b, s| delete_word(b, s, false)),
            ("hola ".into(), 5)
        );
    }

    #[test]
    fn inline_format_toggles() {
        let buf = Buffer::new("una palabra");
        let sel = Selection::new(4, 11);
        let (t, s) = run(
            "una palabra",
            sel,
            Some(toggle_format(&buf, sel, InlineFormat::Bold)),
        );
        assert_eq!(t, "una **palabra**");
        assert_eq!(s, Selection::new(6, 13));
        let buf = Buffer::new(&t);
        let (t, s) = run(&t, s, Some(toggle_format(&buf, s, InlineFormat::Bold)));
        assert_eq!((t.as_str(), s), ("una palabra", Selection::new(4, 11)));
        // Con la selección incluyendo los marcadores también se quitan.
        let buf = Buffer::new("~~x~~");
        let all = Selection::new(0, 5);
        assert_eq!(
            run(
                "~~x~~",
                all,
                Some(toggle_format(&buf, all, InlineFormat::Strike))
            )
            .0,
            "x"
        );
        // Sin selección: par vacío con el cursor dentro.
        let buf = Buffer::new("");
        assert_eq!(
            run(
                "",
                Selection::caret(0),
                Some(toggle_format(&buf, Selection::caret(0), InlineFormat::Code))
            ),
            ("``".into(), Selection::caret(1))
        );
        // Cursiva dentro de negrita: añade, no quita.
        let buf = Buffer::new("**b**");
        let inner = Selection::new(2, 3);
        assert_eq!(
            run(
                "**b**",
                inner,
                Some(toggle_format(&buf, inner, InlineFormat::Italic))
            )
            .0,
            "***b***"
        );
    }

    #[test]
    fn indentation_and_tasks() {
        let text = "- a\n- b\nc";
        let buf = Buffer::new(text);
        let sel = Selection::new(0, 8);
        let (t, s) = run(text, sel, indent(&buf, sel, false));
        assert_eq!(
            t, "\t- a\n\t- b\nc",
            "la línea donde acaba la selección no se toca"
        );
        assert_eq!(s, Selection::new(1, 10));
        let buf = Buffer::new(&t);
        assert_eq!(run(&t, s, indent(&buf, s, true)).0, text);
        let text = "- [ ] a\n- b\nc";
        let buf = Buffer::new(text);
        let sel = Selection::new(0, text.len());
        assert_eq!(
            run(text, sel, toggle_task(&buf, sel)).0,
            "- [x] a\n- [ ] b\n- [ ] c"
        );
        let buf = Buffer::new("x\n- [x] y");
        assert_eq!(
            run(
                "x\n- [x] y",
                Selection::caret(0),
                toggle_task_at(&buf, Selection::caret(0), 1)
            )
            .0,
            "x\n- [ ] y"
        );
        assert!(toggle_task_at(&buf, Selection::caret(0), 0).is_none());
    }

    #[test]
    fn links_and_motions() {
        let buf = Buffer::new("ver doc");
        let sel = Selection::new(4, 7);
        assert_eq!(
            run("ver doc", sel, Some(insert_link(&buf, sel))),
            ("ver [doc]()".into(), Selection::caret(10))
        );
        let buf = Buffer::new("  - item\nxy");
        let s = Selection::caret(8);
        assert_eq!(motion_target(&buf, s, Motion::LineStart, false), 4);
        assert_eq!(
            motion_target(&buf, Selection::caret(4), Motion::LineStart, false),
            0
        );
        assert_eq!(
            motion_target(&buf, s, Motion::LineDown, false),
            11,
            "columna recortada"
        );
        assert_eq!(
            motion_target(&buf, Selection::new(2, 6), Motion::Left, false),
            2
        );
        assert_eq!(select_line(&buf, 3), Selection::new(0, 9));
    }

    #[test]
    fn map_pos_through_edits() {
        let edits = vec![(0..0, "ab".to_owned()), (5..8, "x".to_owned())];
        assert_eq!(map_pos(0, &edits), 2);
        assert_eq!(map_pos(6, &edits), 7);
        assert_eq!(map_pos(9, &edits), 9);
    }
}
