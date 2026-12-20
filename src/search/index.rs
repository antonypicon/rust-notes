//! Índice de texto completo sobre tantivy.
//!
//! Vive en `.rust-notes/search/` y es **desechable**: se puede borrar en
//! cualquier momento y se reconstruye desde las notas. Al abrirlo:
//!
//! * si no existe, es de otra versión del esquema o quedó marcado como
//!   inconsistente (`REBUILD`), se crea vacío y se pide reconstruirlo;
//! * si no se puede leer (archivos dañados), se borra y se crea de nuevo;
//! * si otra instancia lo tiene bloqueado, se usa uno en memoria.
//!
//! Solo el hilo del indexador escribe ([`SearchIndex::apply`]); las consultas
//! usan un [`SearchReader`], que se puede clonar y enviar a otro hilo.

use std::fs;
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tantivy::collector::{Count, TopDocs};
use tantivy::query::{
    AllQuery, BooleanQuery, BoostQuery, FuzzyTermQuery, Occur, PhraseQuery, Query as TantivyQuery,
    RangeQuery, TermQuery,
};
use tantivy::schema::{
    DateOptions, DateTimePrecision, Field, IndexRecordOption, STORED, STRING, Schema,
    TextFieldIndexing, TextOptions, Value,
};
use tantivy::tokenizer::{
    AsciiFoldingFilter, LowerCaser, RemoveLongFilter, SimpleTokenizer, TextAnalyzer,
};
use tantivy::{
    DateTime, DocAddress, Index, IndexReader, IndexWriter, Order, ReloadPolicy, TantivyDocument,
    TantivyError, Term,
};

use super::query::{ClauseKind, DateField, Query, TextField};
use super::snippet::{self, Snippet};
use crate::core::VaultPath;

/// Carpeta del índice dentro de `.rust-notes/`.
pub const SEARCH_DIR: &str = "search";
/// Cambia con el esquema o con el análisis de texto: obliga a reconstruir.
const SCHEMA_VERSION: &str = "1";
const VERSION_FILE: &str = "VERSION";
/// Marca de índice inconsistente (falló una escritura): se reconstruye al abrir.
const REBUILD_FILE: &str = "REBUILD";
const TOKENIZER: &str = "rust_notes";
/// Prefijos más cortos expanden a demasiados términos y no ayudan.
const MIN_PREFIX_CHARS: usize = 2;

#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    #[error("índice de búsqueda: {0}")]
    Index(#[from] TantivyError),
    #[error("índice de búsqueda: {0}")]
    Io(#[from] std::io::Error),
}

/// Lo que se indexa de una nota.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchDoc {
    pub path: VaultPath,
    pub title: String,
    pub body: String,
    /// Claves de etiqueta (minúsculas).
    pub tags: Vec<String>,
    /// Segundos Unix (UTC).
    pub created: Option<i64>,
    pub modified: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SearchChange {
    Upsert(SearchDoc),
    Remove(VaultPath),
    /// Vacía el índice (reconstrucción manual).
    Clear,
}

#[derive(Debug, Clone)]
pub struct SearchHit {
    pub path: VaultPath,
    pub title: String,
    pub modified: Option<i64>,
    pub snippet: Option<Snippet>,
}

#[derive(Debug, Clone, Default)]
pub struct SearchResults {
    pub hits: Vec<SearchHit>,
    /// Coincidencias totales (puede superar `hits.len()`).
    pub total: usize,
    pub elapsed: Duration,
}

#[derive(Debug, Clone, Copy)]
struct Fields {
    path: Field,
    path_text: Field,
    title: Field,
    body: Field,
    tags: Field,
    created: Field,
    modified: Field,
}

fn schema() -> (Schema, Fields) {
    let mut b = Schema::builder();
    let text = |stored: bool| {
        let opts = TextOptions::default().set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer(TOKENIZER)
                .set_index_option(IndexRecordOption::WithFreqsAndPositions),
        );
        if stored { opts.set_stored() } else { opts }
    };
    let date = DateOptions::default()
        .set_indexed()
        .set_fast()
        .set_stored()
        .set_precision(DateTimePrecision::Seconds);
    let fields = Fields {
        path: b.add_text_field("path", STRING | STORED),
        path_text: b.add_text_field("path_text", text(false)),
        // Primer valor: título visible; segundo: nombre de archivo, si difiere.
        title: b.add_text_field("title", text(true)),
        body: b.add_text_field("body", text(true)),
        tags: b.add_text_field("tags", STRING),
        created: b.add_date_field("created", date.clone()),
        modified: b.add_date_field("modified", date),
    };
    (b.build(), fields)
}

/// Análisis de texto: palabras Unicode, minúsculas y sin acentos
/// («Canción» encuentra «cancion»). Sin *stemming*: con prefijos mientras se
/// escribe daría resultados difíciles de entender.
pub fn analyzer() -> TextAnalyzer {
    TextAnalyzer::builder(SimpleTokenizer::default())
        .filter(RemoveLongFilter::limit(64))
        .filter(LowerCaser)
        .filter(AsciiFoldingFilter)
        .build()
}

/// Palabras normalizadas de `text`, como las indexa tantivy.
pub fn tokens(analyzer: &mut TextAnalyzer, text: &str) -> Vec<String> {
    let mut stream = analyzer.token_stream(text);
    let mut out = Vec::new();
    while let Some(token) = stream.next() {
        out.push(token.text.clone());
    }
    out
}

pub struct SearchIndex {
    writer: IndexWriter<TantivyDocument>,
    reader: IndexReader,
    fields: Fields,
    /// Carpeta en disco (`None`: en memoria).
    dir: Option<PathBuf>,
}

/// Resultado de abrir el índice.
pub struct Opened {
    pub index: SearchIndex,
    /// Está vacío o incompleto: hay que volver a indexar todas las notas.
    pub rebuild: bool,
    /// Problema no fatal (reconstruido, en memoria).
    pub warning: Option<String>,
}

impl SearchIndex {
    /// Abre o crea el índice en `dir`; si no puede, lo crea en memoria.
    pub fn open_or_memory(dir: &Path) -> Result<Opened, SearchError> {
        match Self::open(dir) {
            Ok(opened) => Ok(opened),
            Err(err) => {
                tracing::warn!(%err, "índice de búsqueda en memoria");
                Ok(Opened {
                    index: Self::in_memory()?,
                    rebuild: true,
                    warning: Some(format!("búsqueda solo en memoria: {err}")),
                })
            }
        }
    }

    pub fn open(dir: &Path) -> Result<Opened, SearchError> {
        let current = fs::read_to_string(dir.join(VERSION_FILE)).is_ok_and(|v| v == SCHEMA_VERSION)
            && !dir.join(REBUILD_FILE).exists();
        if current {
            // tantivy puede entrar en pánico (en vez de devolver un error) al
            // leer archivos dañados: se trata igual que un error.
            let existing =
                std::panic::catch_unwind(|| Self::open_existing(dir)).unwrap_or_else(|_| {
                    Err(TantivyError::InternalError("archivos dañados".into()).into())
                });
            match existing {
                Ok(index) => {
                    return Ok(Opened {
                        index,
                        rebuild: false,
                        warning: None,
                    });
                }
                // Otra instancia lo está usando: no se toca.
                Err(SearchError::Index(err @ TantivyError::LockFailure(..))) => {
                    return Err(err.into());
                }
                Err(err) => {
                    tracing::warn!(%err, "índice de búsqueda dañado; se reconstruye");
                    let index = Self::create(dir)?;
                    return Ok(Opened {
                        index,
                        rebuild: true,
                        warning: Some(format!("índice de búsqueda reconstruido ({err})")),
                    });
                }
            }
        }
        Ok(Opened {
            index: Self::create(dir)?,
            rebuild: true,
            warning: None,
        })
    }

    pub fn in_memory() -> Result<Self, SearchError> {
        let (schema, fields) = schema();
        Self::with_index(Index::create_in_ram(schema), fields, None)
    }

    fn open_existing(dir: &Path) -> Result<Self, SearchError> {
        let (schema, fields) = schema();
        let index = Index::open_in_dir(dir)?;
        if index.schema() != schema {
            return Err(TantivyError::SchemaError("esquema distinto".into()).into());
        }
        let opened = Self::with_index(index, fields, Some(dir.to_path_buf()))?;
        // Leer las cabeceras de todos los segmentos detecta archivos que faltan.
        opened.reader.searcher().search(&AllQuery, &Count)?;
        Ok(opened)
    }

    fn create(dir: &Path) -> Result<Self, SearchError> {
        if dir.exists() {
            fs::remove_dir_all(dir)?;
        }
        fs::create_dir_all(dir)?;
        let (schema, fields) = schema();
        let index = Index::create_in_dir(dir, schema)?;
        let created = Self::with_index(index, fields, Some(dir.to_path_buf()))?;
        fs::write(dir.join(VERSION_FILE), SCHEMA_VERSION)?;
        Ok(created)
    }

    fn with_index(index: Index, fields: Fields, dir: Option<PathBuf>) -> Result<Self, SearchError> {
        index.tokenizers().register(TOKENIZER, analyzer());
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(2));
        let writer = index.writer_with_num_threads(threads, threads * 24_000_000)?;
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()?;
        Ok(Self {
            writer,
            reader,
            fields,
            dir,
        })
    }

    pub fn is_persistent(&self) -> bool {
        self.dir.is_some()
    }

    /// Aplica los cambios y los hace visibles a los lectores. Si falla, se
    /// descartan y el índice queda marcado para reconstruirse al reabrir.
    pub fn apply(&mut self, changes: &[SearchChange]) -> Result<(), SearchError> {
        if changes.is_empty() {
            return Ok(());
        }
        let result = self.write(changes);
        if result.is_err() {
            let _ = self.writer.rollback();
            if let Some(dir) = &self.dir {
                let _ = fs::write(dir.join(REBUILD_FILE), "");
            }
        }
        result
    }

    fn write(&mut self, changes: &[SearchChange]) -> Result<(), SearchError> {
        let f = self.fields;
        for change in changes {
            match change {
                SearchChange::Clear => {
                    self.writer.delete_all_documents()?;
                }
                SearchChange::Remove(path) => {
                    self.writer
                        .delete_term(Term::from_field_text(f.path, path.as_str()));
                }
                SearchChange::Upsert(doc) => {
                    self.writer
                        .delete_term(Term::from_field_text(f.path, doc.path.as_str()));
                    self.writer.add_document(self.document(doc))?;
                }
            }
        }
        self.writer.commit()?;
        self.reader.reload()?;
        Ok(())
    }

    fn document(&self, doc: &SearchDoc) -> TantivyDocument {
        let f = self.fields;
        let mut d = TantivyDocument::default();
        d.add_text(f.path, doc.path.as_str());
        d.add_text(f.path_text, doc.path.as_str());
        let stem = doc.path.file_stem();
        d.add_text(
            f.title,
            if doc.title.is_empty() {
                stem
            } else {
                &doc.title
            },
        );
        if !doc.title.is_empty() && doc.title != stem {
            d.add_text(f.title, stem);
        }
        d.add_text(f.body, &doc.body);
        for tag in &doc.tags {
            // Cada nivel: `a/b/c` se encuentra también con `a` y `a/b`.
            for (i, _) in tag.match_indices('/') {
                d.add_text(f.tags, &tag[..i]);
            }
            d.add_text(f.tags, tag);
        }
        if let Some(secs) = doc.created {
            d.add_date(f.created, DateTime::from_timestamp_secs(secs));
        }
        if let Some(secs) = doc.modified {
            d.add_date(f.modified, DateTime::from_timestamp_secs(secs));
        }
        d
    }

    /// Número de notas indexadas (visibles para los lectores).
    pub fn len(&self) -> u64 {
        self.reader.searcher().num_docs()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn reader(&self) -> SearchReader {
        SearchReader {
            reader: self.reader.clone(),
            fields: self.fields,
        }
    }
}

/// Lector del índice; ve los cambios en cuanto el escritor los confirma.
#[derive(Clone)]
pub struct SearchReader {
    reader: IndexReader,
    fields: Fields,
}

impl std::fmt::Debug for SearchReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SearchReader")
    }
}

impl SearchReader {
    /// Ejecuta `query`: por relevancia si hay texto, por fecha de
    /// modificación (más reciente primero) si solo hay filtros.
    pub fn search(&self, query: &Query, limit: usize) -> Result<SearchResults, SearchError> {
        let started = Instant::now();
        let mut analyzer = analyzer();
        let Some(compiled) = self.compile(query, &mut analyzer) else {
            return Ok(SearchResults::default());
        };
        let searcher = self.reader.searcher();
        let limit = limit.max(1);
        let (addresses, total): (Vec<DocAddress>, usize) = if query.has_positive_text() {
            let (top, total) = searcher.search(
                &compiled,
                &(TopDocs::with_limit(limit).order_by_score(), Count),
            )?;
            (top.into_iter().map(|(_, a)| a).collect(), total)
        } else {
            let by_date =
                TopDocs::with_limit(limit).order_by_fast_field::<DateTime>("modified", Order::Desc);
            let (top, total) = searcher.search(&compiled, &(by_date, Count))?;
            (top.into_iter().map(|(_, a)| a).collect(), total)
        };

        let terms = snippet::terms(&mut analyzer, query);
        let f = self.fields;
        let mut hits = Vec::with_capacity(addresses.len());
        for address in addresses {
            let doc: TantivyDocument = searcher.doc(address)?;
            let text = |field| doc.get_first(field).and_then(|v| v.as_str()).unwrap_or("");
            let Ok(path) = VaultPath::parse(text(f.path)) else {
                continue;
            };
            hits.push(SearchHit {
                title: text(f.title).to_owned(),
                modified: doc
                    .get_first(f.modified)
                    .and_then(|v| v.as_datetime())
                    .map(DateTime::into_timestamp_secs),
                snippet: snippet::make(&mut analyzer, text(f.body), &terms),
                path,
            });
        }
        Ok(SearchResults {
            hits,
            total,
            elapsed: started.elapsed(),
        })
    }

    /// Traduce la consulta; `None` si no queda nada que buscar.
    fn compile(&self, query: &Query, analyzer: &mut TextAnalyzer) -> Option<BooleanQuery> {
        let f = self.fields;
        let mut clauses: Vec<(Occur, Box<dyn TantivyQuery>)> = Vec::new();
        for clause in &query.clauses {
            let compiled: Box<dyn TantivyQuery> = match &clause.kind {
                ClauseKind::Text {
                    field,
                    text,
                    phrase,
                    prefix,
                } => {
                    let fields: &[(Field, f32)] = match field {
                        TextField::Any => &[(f.title, 2.0), (f.body, 1.0)],
                        TextField::Title => &[(f.title, 1.0)],
                        TextField::Path => &[(f.path_text, 1.0)],
                    };
                    let words = tokens(analyzer, text);
                    match text_query(fields, &words, *phrase, *prefix) {
                        Some(q) => q,
                        None => continue,
                    }
                }
                ClauseKind::Tag(key) => Box::new(TermQuery::new(
                    Term::from_field_text(f.tags, key),
                    IndexRecordOption::Basic,
                )),
                ClauseKind::Date { field, start, end } => {
                    let field = match field {
                        DateField::Created => f.created,
                        DateField::Modified => f.modified,
                    };
                    if matches!((start, end), (Bound::Unbounded, Bound::Unbounded)) {
                        continue;
                    }
                    let term = |secs: &i64| {
                        Term::from_field_date_for_search(
                            field,
                            DateTime::from_timestamp_secs(*secs),
                        )
                    };
                    Box::new(RangeQuery::new(
                        start.as_ref().map(term),
                        end.as_ref().map(term),
                    ))
                }
            };
            let occur = if clause.negated {
                Occur::MustNot
            } else {
                Occur::Must
            };
            clauses.push((occur, compiled));
        }
        if clauses.is_empty() {
            return None;
        }
        if !clauses.iter().any(|(o, _)| *o == Occur::Must) {
            clauses.push((Occur::Must, Box::new(AllQuery)));
        }
        Some(BooleanQuery::new(clauses))
    }
}

/// Todas las palabras deben aparecer, cada una en cualquiera de los campos.
fn text_query(
    fields: &[(Field, f32)],
    words: &[String],
    phrase: bool,
    prefix: bool,
) -> Option<Box<dyn TantivyQuery>> {
    let boosted = |q: Box<dyn TantivyQuery>, boost: f32| -> Box<dyn TantivyQuery> {
        if boost == 1.0 {
            q
        } else {
            Box::new(BoostQuery::new(q, boost))
        }
    };
    if words.is_empty() {
        return None;
    }
    if phrase && words.len() > 1 {
        let any = fields
            .iter()
            .map(|&(field, boost)| {
                let terms = words
                    .iter()
                    .map(|w| Term::from_field_text(field, w))
                    .collect();
                (
                    Occur::Should,
                    boosted(Box::new(PhraseQuery::new(terms)), boost),
                )
            })
            .collect();
        return Some(Box::new(BooleanQuery::new(any)));
    }
    let last = words.len() - 1;
    let all = words
        .iter()
        .enumerate()
        .map(|(i, word)| {
            let mut any: Vec<(Occur, Box<dyn TantivyQuery>)> = Vec::new();
            for &(field, boost) in fields {
                let term = Term::from_field_text(field, word);
                if prefix && i == last && word.chars().count() >= MIN_PREFIX_CHARS {
                    any.push((
                        Occur::Should,
                        boosted(
                            Box::new(FuzzyTermQuery::new_prefix(term.clone(), 0, true)),
                            boost,
                        ),
                    ));
                }
                any.push((
                    Occur::Should,
                    boosted(
                        Box::new(TermQuery::new(term, IndexRecordOption::WithFreqs)),
                        boost,
                    ),
                ));
            }
            let q: Box<dyn TantivyQuery> = Box::new(BooleanQuery::new(any));
            (Occur::Must, q)
        })
        .collect();
    Some(Box::new(BooleanQuery::new(all)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::date::parse_instant;
    use crate::search::query::parse;

    fn doc(path: &str, title: &str, body: &str, tags: &[&str], modified: &str) -> SearchDoc {
        SearchDoc {
            path: VaultPath::parse(path).unwrap(),
            title: title.into(),
            body: body.into(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            created: parse_instant("2024-01-10"),
            modified: parse_instant(modified),
        }
    }

    fn fixture() -> SearchIndex {
        let mut index = SearchIndex::in_memory().unwrap();
        index
            .apply(&[
                SearchChange::Upsert(doc(
                    "Proyectos/Plan.md",
                    "Plan de proyecto",
                    "# Plan\nUsar egui para la interfaz.\nLa canción del verano.",
                    &["proyecto/activo"],
                    "2024-03-15",
                )),
                SearchChange::Upsert(doc(
                    "Diario/2024-03-01.md",
                    "",
                    "Hoy probé egui y tantivy.\nNada de interfaz web.",
                    &["diario"],
                    "2024-03-01",
                )),
                SearchChange::Upsert(doc(
                    "Ideas.md",
                    "Ideas sueltas",
                    "Una interfaz de terminal. Plan B.",
                    &["proyecto"],
                    "2023-12-24",
                )),
            ])
            .unwrap();
        index
    }

    fn paths(index: &SearchIndex, query: &str) -> Vec<String> {
        let now = parse_instant("2024-03-16").unwrap();
        let results = index.reader().search(&parse(query, now), 50).unwrap();
        results
            .hits
            .into_iter()
            .map(|h| h.path.as_str().to_owned())
            .collect()
    }

    fn sorted(index: &SearchIndex, query: &str) -> Vec<String> {
        let mut p = paths(index, query);
        p.sort();
        p
    }

    #[test]
    fn words_accents_prefixes_and_phrases() {
        let index = fixture();
        assert_eq!(index.len(), 3);
        assert_eq!(
            sorted(&index, "egui"),
            ["Diario/2024-03-01.md", "Proyectos/Plan.md"]
        );
        assert_eq!(paths(&index, "CANCION "), ["Proyectos/Plan.md"]);
        assert_eq!(sorted(&index, "tant"), ["Diario/2024-03-01.md"], "prefijo");
        assert!(paths(&index, "tant ").is_empty(), "palabra completa");
        assert_eq!(paths(&index, "egui interfaz -web"), ["Proyectos/Plan.md"]);
        assert_eq!(paths(&index, "\"interfaz de terminal\""), ["Ideas.md"]);
        assert!(paths(&index, "\"terminal de interfaz\"").is_empty());
        // El título pesa más que el contenido.
        assert_eq!(paths(&index, "plan ")[0], "Proyectos/Plan.md");
        // El nombre de archivo también es título.
        assert_eq!(paths(&index, "title:2024"), ["Diario/2024-03-01.md"]);
        assert_eq!(paths(&index, "path:proyectos"), ["Proyectos/Plan.md"]);
        assert!(paths(&index, "!!!").is_empty());
    }

    #[test]
    fn filters_and_date_order() {
        let index = fixture();
        assert_eq!(
            sorted(&index, "tag:proyecto"),
            ["Ideas.md", "Proyectos/Plan.md"]
        );
        assert_eq!(paths(&index, "#proyecto/activo"), ["Proyectos/Plan.md"]);
        assert_eq!(paths(&index, "-tag:proyecto"), ["Diario/2024-03-01.md"]);
        assert_eq!(
            paths(&index, "modified:2024-03"),
            ["Proyectos/Plan.md", "Diario/2024-03-01.md"]
        );
        assert_eq!(paths(&index, "modified:<2024"), ["Ideas.md"]);
        assert_eq!(paths(&index, "modified:7d"), ["Proyectos/Plan.md"]);
        assert_eq!(
            paths(&index, "created:2024-01-10 interfaz web"),
            ["Diario/2024-03-01.md"]
        );
        // Solo filtros: más reciente primero.
        assert_eq!(
            paths(&index, "created:2024"),
            ["Proyectos/Plan.md", "Diario/2024-03-01.md", "Ideas.md"]
        );
    }

    #[test]
    fn hits_carry_title_date_and_snippet() {
        let index = fixture();
        let now = 0;
        let results = index.reader().search(&parse("verano", now), 10).unwrap();
        assert_eq!(results.total, 1);
        let hit = &results.hits[0];
        assert_eq!(hit.title, "Plan de proyecto");
        assert_eq!(hit.modified, parse_instant("2024-03-15"));
        let snippet = hit.snippet.as_ref().unwrap();
        assert_eq!(snippet.line, 2);
        assert_eq!(&snippet.text[snippet.highlights[0].clone()], "verano");
        // Sin título se muestra el nombre del archivo.
        let results = index.reader().search(&parse("tantivy", now), 10).unwrap();
        assert_eq!(results.hits[0].title, "2024-03-01");
    }

    #[test]
    fn upsert_replaces_and_remove_deletes() {
        let mut index = fixture();
        let reader = index.reader();
        index
            .apply(&[
                SearchChange::Upsert(doc("Ideas.md", "Ideas", "solo gatos", &[], "2024-01-01")),
                SearchChange::Remove(VaultPath::parse("Diario/2024-03-01.md").unwrap()),
            ])
            .unwrap();
        assert_eq!(index.len(), 2);
        assert!(paths(&index, "terminal ").is_empty());
        assert_eq!(paths(&index, "gatos"), ["Ideas.md"]);
        // Los lectores ya creados ven los cambios.
        assert_eq!(reader.search(&parse("gatos", 0), 5).unwrap().total, 1);
        index.apply(&[SearchChange::Clear]).unwrap();
        assert!(index.is_empty());
    }

    #[test]
    fn reopen_rebuild_and_corruption() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SEARCH_DIR);
        let opened = SearchIndex::open(&path).unwrap();
        assert!(opened.rebuild, "nuevo: hay que indexar todo");
        let mut index = opened.index;
        assert!(index.is_persistent());
        index
            .apply(&[SearchChange::Upsert(doc(
                "a.md",
                "",
                "hola",
                &[],
                "2024-01-01",
            ))])
            .unwrap();
        drop(index);

        let opened = SearchIndex::open(&path).unwrap();
        assert!(!opened.rebuild && opened.warning.is_none());
        assert_eq!(opened.index.len(), 1);
        drop(opened);

        // Otra versión del esquema: se recrea vacío.
        fs::write(path.join(VERSION_FILE), "0").unwrap();
        let opened = SearchIndex::open(&path).unwrap();
        assert!(opened.rebuild);
        assert!(opened.index.is_empty());
        let mut index = opened.index;
        index
            .apply(&[SearchChange::Upsert(doc(
                "a.md",
                "",
                "hola",
                &[],
                "2024-01-01",
            ))])
            .unwrap();
        drop(index);

        // Archivos de segmento dañados: se detecta y se reconstruye.
        for entry in fs::read_dir(&path).unwrap() {
            let p = entry.unwrap().path();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            if name.ends_with(".idx") || name.ends_with(".store") || name.ends_with(".term") {
                fs::write(&p, b"basura").unwrap();
            }
        }
        let opened = SearchIndex::open(&path).unwrap();
        assert!(opened.rebuild);
        assert!(opened.warning.is_some(), "debe avisar de la reconstrucción");
        assert!(opened.index.is_empty());
        drop(opened);

        // La marca REBUILD también obliga a reconstruir.
        fs::write(path.join(REBUILD_FILE), "").unwrap();
        let opened = SearchIndex::open(&path).unwrap();
        assert!(opened.rebuild);
        assert!(!path.join(REBUILD_FILE).exists());
    }

    #[test]
    fn locked_index_falls_back_to_memory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SEARCH_DIR);
        let first = SearchIndex::open(&path).unwrap();
        let second = SearchIndex::open_or_memory(&path).unwrap();
        assert!(!second.index.is_persistent());
        assert!(second.rebuild && second.warning.is_some());
        drop(first);
    }
}
