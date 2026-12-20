//! Hilo de consultas de la búsqueda global.
//!
//! Recibe un [`SearchReader`] del indexador y las consultas de la UI. Si
//! llegan varias seguidas (el usuario escribe) solo se ejecuta la última, y
//! cuando el índice cambia se repite la consulta actual para que los
//! resultados no queden obsoletos. Así una indexación larga nunca retrasa
//! una búsqueda: el indexador escribe en su hilo y este solo lee.

use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};

use super::{Notifier, ServiceEvent};
use crate::core::date;
use crate::search::{self, SearchReader, SearchResults};

/// Resultados como máximo por consulta.
pub const SEARCH_LIMIT: usize = 200;

#[derive(Debug)]
pub(super) enum SearchMsg {
    Reader(SearchReader),
    Query {
        id: u64,
        text: String,
    },
    /// El índice cambió.
    Changed,
}

pub(super) fn start(
    root: PathBuf,
    events: Sender<ServiceEvent>,
    notifier: Notifier,
) -> std::io::Result<Sender<SearchMsg>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("search".into())
        .spawn(move || run(root, rx, events, notifier))?;
    Ok(tx)
}

fn run(root: PathBuf, rx: Receiver<SearchMsg>, events: Sender<ServiceEvent>, notifier: Notifier) {
    let mut reader: Option<SearchReader> = None;
    let mut current: Option<(u64, String)> = None;
    while let Ok(first) = rx.recv() {
        let mut pending = false;
        for msg in std::iter::once(first).chain(rx.try_iter()) {
            match msg {
                SearchMsg::Reader(r) => {
                    reader = Some(r);
                    pending = current.is_some();
                }
                SearchMsg::Query { id, text } => {
                    current = Some((id, text));
                    pending = true;
                }
                SearchMsg::Changed => pending |= current.is_some(),
            }
        }
        let (Some(reader), Some((id, text)), true) = (&reader, &current, pending) else {
            continue;
        };
        let query = search::parse(text, date::now_secs());
        // tantivy puede entrar en pánico con un índice dañado en disco. Solo
        // se lee: si ocurre, no queda ningún estado a medias que observar.
        let search = AssertUnwindSafe(|| reader.search(&query, SEARCH_LIMIT));
        let result = std::panic::catch_unwind(search)
            .unwrap_or_else(|_| {
                Err(search::SearchError::Io(std::io::Error::other(
                    "índice dañado; usa «Reconstruir índices»",
                )))
            })
            .map_err(|e| e.to_string());
        let event = ServiceEvent::SearchFinished {
            root: root.clone(),
            id: *id,
            text: text.clone(),
            errors: query.errors,
            result,
        };
        if events.send(event).is_err() {
            return;
        }
        notifier();
    }
}

impl SearchResults {
    pub fn is_empty(&self) -> bool {
        self.hits.is_empty()
    }
}
