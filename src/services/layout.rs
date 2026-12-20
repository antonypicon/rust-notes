//! Hilo del layout del grafo.
//!
//! Construye el [`GraphModel`] a partir de la última instantánea del grafo de
//! conocimiento y ejecuta pasos de [`Layout`] hasta que se estabiliza,
//! publicando posiciones como mucho cada [`PUBLISH_EVERY`]. Estable, se
//! queda esperando: en reposo no consume CPU. Recuerda la posición de cada
//! nota para que cambiar de filtro no redistribuya el grafo.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use super::{Notifier, ServiceEvent};
use crate::core::VaultPath;
use crate::core::graph::KnowledgeGraph;
use crate::graph::{GraphFilter, GraphModel, Layout, Point};

const PUBLISH_EVERY: Duration = Duration::from_millis(33);

#[derive(Debug)]
pub enum LayoutRequest {
    Build {
        graph: Arc<KnowledgeGraph>,
        filter: GraphFilter,
        active: Option<VaultPath>,
    },
    /// Fija un nodo (arrastre) o lo suelta (`None`). `generation` es la del
    /// modelo que se estaba mostrando.
    Pin {
        generation: u64,
        node: usize,
        at: Option<Point>,
    },
}

/// Mantiene vivo el hilo; termina al soltarlo.
#[derive(Debug)]
pub struct GraphLayouter {
    tx: Sender<LayoutRequest>,
}

impl GraphLayouter {
    pub fn send(&self, request: LayoutRequest) {
        if self.tx.send(request).is_err() {
            tracing::warn!("el hilo del grafo ya no está activo");
        }
    }
}

pub(super) fn start(
    events: Sender<ServiceEvent>,
    notifier: Notifier,
) -> std::io::Result<GraphLayouter> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("graph-layout".into())
        .spawn(move || run(rx, events, notifier))?;
    Ok(GraphLayouter { tx })
}

fn run(rx: Receiver<LayoutRequest>, events: Sender<ServiceEvent>, notifier: Notifier) {
    let mut memory: HashMap<VaultPath, Point> = HashMap::new();
    let mut current: Option<(u64, Arc<GraphModel>, Layout)> = None;
    let mut generation = 0;
    let mut published = Instant::now();
    loop {
        let running = current.as_ref().is_some_and(|(_, _, l)| !l.is_settled());
        // Estable: esperar. En marcha: solo mirar si hay algo nuevo.
        let mut requests = Vec::new();
        if !running {
            match rx.recv() {
                Ok(r) => requests.push(r),
                Err(_) => return,
            }
        }
        loop {
            match rx.try_recv() {
                Ok(r) => requests.push(r),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        // Solo cuenta la última reconstrucción.
        if let Some(i) = requests
            .iter()
            .rposition(|r| matches!(r, LayoutRequest::Build { .. }))
        {
            if let LayoutRequest::Build {
                graph,
                filter,
                active,
            } = &requests[i]
            {
                if let Some((_, model, layout)) = &current {
                    remember(&mut memory, model, layout);
                }
                let model = Arc::new(GraphModel::build(graph, filter, active.as_ref()));
                let layout = Layout::new(&model, |p| memory.get(p).copied());
                generation += 1;
                current = Some((generation, model, layout));
                published = Instant::now() - PUBLISH_EVERY;
            }
            requests.drain(..=i);
        }
        let Some((gen_now, model, layout)) = &mut current else {
            continue;
        };
        for request in requests {
            if let LayoutRequest::Pin {
                generation,
                node,
                at,
            } = request
                && generation == *gen_now
            {
                layout.pin(node, at);
            }
        }
        // Pasos durante ~un frame; luego publicar si toca.
        let started = Instant::now();
        while !layout.is_settled() && started.elapsed() < Duration::from_millis(15) {
            layout.step();
        }
        let settled = layout.is_settled();
        if settled || published.elapsed() >= PUBLISH_EVERY {
            published = Instant::now();
            if settled {
                remember(&mut memory, model, layout);
            }
            let event = ServiceEvent::GraphLayout {
                generation: *gen_now,
                model: model.clone(),
                positions: Arc::new(layout.positions().to_vec()),
                settled,
            };
            if events.send(event).is_err() {
                return;
            }
            notifier();
        }
    }
}

fn remember(memory: &mut HashMap<VaultPath, Point>, model: &GraphModel, layout: &Layout) {
    for (node, &p) in model.nodes.iter().zip(layout.positions()) {
        memory.insert(node.path.clone(), p);
    }
}
