//! Aceptación de la Fase 4 sin ventana, por los mismos servicios que usa la
//! aplicación: escanear, indexar, resolver enlaces (duplicados, rutas,
//! mayúsculas) y renombrar actualizando todas las referencias.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rust_notes::core::graph::KnowledgeGraph;
use rust_notes::core::links::Resolution;
use rust_notes::core::{FileTree, NoteStore, VaultPath};
use rust_notes::services::{
    BackgroundTasks, FileEntry, FileOp, FileOpOutcome, IndexRequest, Indexer, LinkPlan,
    ServiceEvent,
};

const FIXTURE: &[(&str, &str)] = &[
    (
        "Inicio.md",
        "---\ntags: [hub]\n---\n# Inicio\n[[Ideas]] · [[proyectos/plan]] · [[Plan]] · [[NADA]]\n",
    ),
    ("Proyectos/Plan.md", "#proyecto [[Inicio]]\n"),
    ("Archivo/Plan.md", "Viejo plan. [i](../Inicio.md)\n"),
    ("Archivo/Notas.md", "[[Plan]] es el de esta carpeta.\n"),
    (
        "Personal/Ideas.md",
        "#proyecto/ideas\n[p](../Proyectos/Plan.md#fases)\n",
    ),
    ("Recursos/logo.png", "png"),
];

fn vault() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in FIXTURE {
        let full = dir.path().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }
    dir
}

fn p(s: &str) -> VaultPath {
    VaultPath::parse(s).unwrap()
}

fn tasks() -> BackgroundTasks {
    BackgroundTasks::new(Arc::new(|| {}))
}

/// Espera el siguiente evento que cumpla `pick`.
fn wait<T>(tasks: &BackgroundTasks, mut pick: impl FnMut(ServiceEvent) -> Option<T>) -> T {
    for _ in 0..500 {
        for event in tasks.poll() {
            if let Some(found) = pick(event) {
                return found;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("el evento esperado no llegó");
}

fn index(tasks: &BackgroundTasks, indexer: &Indexer, root: &Path) -> Arc<KnowledgeGraph> {
    let tree = FileTree::scan(root).unwrap();
    indexer.send(IndexRequest::Sync(FileEntry::from_tree(&tree)));
    wait(tasks, |e| match e {
        ServiceEvent::IndexUpdated { graph, .. } => Some(graph),
        _ => None,
    })
}

#[test]
fn resolution_backlinks_and_tags_from_fixtures() {
    let dir = vault();
    let tasks = tasks();
    let indexer = tasks.start_indexer(NoteStore::new(dir.path())).unwrap();
    let graph = index(&tasks, &indexer, dir.path());
    let r = graph.resolver();

    // Ruta explícita, sin distinguir mayúsculas.
    assert_eq!(
        r.resolve_name(&p("Inicio.md"), "proyectos/plan"),
        Resolution::Unique(p("Proyectos/Plan.md"))
    );
    // Nombre duplicado: ambiguo, primero el de la misma carpeta.
    assert_eq!(
        r.resolve_name(&p("Archivo/Notas.md"), "Plan"),
        Resolution::Ambiguous(vec![p("Archivo/Plan.md"), p("Proyectos/Plan.md")])
    );
    assert_eq!(r.resolve_name(&p("Inicio.md"), "nada"), Resolution::Missing);

    let sources = |path: &str| -> Vec<String> {
        graph
            .backlinks(&p(path))
            .iter()
            .map(|b| format!("{}×{}", b.source, b.lines.len()))
            .collect()
    };
    // Desde la raíz, «Plan» es ambiguo y gana alfabéticamente Archivo/Plan;
    // [[proyectos/plan]] y el enlace Markdown llegan a Proyectos/Plan.
    assert_eq!(
        sources("Proyectos/Plan.md"),
        ["Inicio.md×1", "Personal/Ideas.md×1"]
    );
    assert_eq!(
        sources("Archivo/Plan.md"),
        ["Archivo/Notas.md×1", "Inicio.md×1"]
    );
    assert_eq!(
        sources("Inicio.md"),
        ["Archivo/Plan.md×1", "Proyectos/Plan.md×1"]
    );
    assert_eq!(graph.broken_links().len(), 1);
    assert_eq!(graph.broken_links()[0].target, "NADA");

    let tags: Vec<_> = graph
        .tags()
        .iter()
        .map(|t| (t.key.as_str(), t.count))
        .collect();
    assert_eq!(tags, [("hub", 1), ("proyecto", 1), ("proyecto/ideas", 1)]);
    assert_eq!(graph.notes_with_tag("proyecto").len(), 2);

    // El índice persiste en el vault (datos derivados) y se reutiliza.
    assert!(dir.path().join(".rust-notes/index.sqlite").is_file());
}

#[test]
fn renaming_updates_every_reference_and_the_index() {
    let dir = vault();
    let tasks = tasks();
    let store = NoteStore::new(dir.path());
    let indexer = tasks.start_indexer(store.clone()).unwrap();
    let graph = index(&tasks, &indexer, dir.path());

    tasks.relocate(
        store.clone(),
        FileOp::Rename {
            path: p("Proyectos/Plan.md"),
            new_name: "Hoja de ruta".into(),
        },
        LinkPlan {
            graph,
            open: Vec::new(),
        },
    );
    let (to, updated) = wait(&tasks, |e| match e {
        ServiceEvent::FileOpFinished { result, .. } => match result.unwrap() {
            FileOpOutcome::Renamed { to, updated, .. } => Some((to, updated)),
            other => panic!("{other:?}"),
        },
        _ => None,
    });
    assert_eq!(to, p("Proyectos/Hoja de ruta.md"));
    assert_eq!(updated, [p("Inicio.md"), p("Personal/Ideas.md")]);

    let read = |f: &str| std::fs::read_to_string(dir.path().join(f)).unwrap();
    assert_eq!(
        read("Inicio.md"),
        "---\ntags: [hub]\n---\n# Inicio\n[[Ideas]] · [[Proyectos/Hoja de ruta]] · [[Plan]] · [[NADA]]\n",
        "el [[Plan]] ambiguo apuntaba a Archivo/Plan y sigue igual"
    );
    assert_eq!(
        read("Personal/Ideas.md"),
        "#proyecto/ideas\n[p](../Proyectos/Hoja%20de%20ruta.md#fases)\n"
    );
    assert_eq!(
        read("Archivo/Notas.md"),
        "[[Plan]] es el de esta carpeta.\n"
    );

    // Tras reindexar, los backlinks siguen a la nota renombrada.
    let graph = index(&tasks, &indexer, dir.path());
    assert_eq!(graph.backlinks(&p("Proyectos/Hoja de ruta.md")).len(), 2);
    assert!(graph.backlinks(&p("Proyectos/Plan.md")).is_empty());
    assert_eq!(graph.broken_links().len(), 1, "ningún enlace nuevo roto");
}
