//! Búsqueda de texto completo (Fase 5).
//!
//! * [`query`]: lenguaje de consulta (puro, sin tantivy).
//! * [`index`]: índice tantivy desechable en `.rust-notes/search/`.
//! * [`snippet`]: fragmentos con coincidencias resaltadas.
//!
//! No depende de egui; el indexador ([`crate::services`]) lo mantiene al día
//! y un hilo propio atiende las consultas.

pub mod index;
pub mod query;
pub mod snippet;

pub use index::{
    Opened, SEARCH_DIR, SearchChange, SearchDoc, SearchError, SearchHit, SearchIndex, SearchReader,
    SearchResults,
};
pub use query::{Query, parse};
pub use snippet::Snippet;
