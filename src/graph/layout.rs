//! Distribución de fuerzas (Fruchterman–Reingold) para el grafo.
//!
//! Los nodos se repelen y las aristas actúan como muelles; una gravedad débil
//! mantiene juntos los componentes sueltos. La repulsión entre todos los
//! pares se aproxima con Barnes–Hut (un quadtree donde los grupos lejanos
//! cuentan como un solo cuerpo), así que cada paso es O(n log n + aristas).
//! Con un recorte por distancia sería más simple, pero los grafos muy
//! enlazados se comprimen hasta que todo queda «cerca» y vuelve a ser O(n²).
//! La «temperatura» limita cuánto se mueve un nodo por paso y baja en cada
//! uno: cuando es mínima el layout está estable y no se vuelve a calcular.
//!
//! Es determinista (sin azar) y no depende de egui; corre en un hilo propio
//! (`services::layout`).

use super::model::GraphModel;
use crate::core::VaultPath;

pub type Point = [f32; 2];

/// Distancia ideal entre nodos enlazados (unidades del mundo).
pub const K: f32 = 40.0;
/// Más allá no hay repulsión: si no, la masa de todo el grafo empuja a los
/// nodos sueltos tan lejos que el encuadre deja el resto diminuto.
const RANGE: f32 = 15.0 * K;
/// Barnes–Hut: un grupo cuenta como un cuerpo si tamaño / distancia < θ.
const THETA: f32 = 0.9;
const GRAVITY: f32 = 0.02;
const COOLING: f32 = 0.985;
const MIN_TEMPERATURE: f32 = 0.3;

pub struct Layout {
    pos: Vec<Point>,
    edges: Vec<(u32, u32)>,
    pinned: Vec<bool>,
    temperature: f32,
}

impl Layout {
    /// `seed` da la posición anterior de una nota, si la tenía: así cambiar
    /// de filtro no redistribuye todo. Las nuevas se colocan en espiral.
    pub fn new(model: &GraphModel, seed: impl Fn(&VaultPath) -> Option<Point>) -> Self {
        let mut fresh = 0;
        let pos: Vec<Point> = model
            .nodes
            .iter()
            .enumerate()
            .map(|(i, node)| {
                seed(&node.path).unwrap_or_else(|| {
                    fresh += 1;
                    // Espiral de ángulo áureo: reparto uniforme sin azar.
                    let r = K * 0.9 * (i as f32 + 0.5).sqrt();
                    let a = i as f32 * 2.399_963;
                    [r * a.cos(), r * a.sin()]
                })
            })
            .collect();
        let n = pos.len() as f32;
        let temperature = if fresh * 4 > pos.len() {
            K * (1.0 + n.sqrt() / 4.0)
        } else {
            K / 2.0
        };
        Self {
            pinned: vec![false; pos.len()],
            edges: model.edges.clone(),
            pos,
            temperature,
        }
    }

    pub fn positions(&self) -> &[Point] {
        &self.pos
    }

    pub fn is_settled(&self) -> bool {
        self.temperature < MIN_TEMPERATURE
    }

    /// Fija un nodo en `at` (arrastre) o lo suelta (`None`); el resto se
    /// reacomoda.
    pub fn pin(&mut self, node: usize, at: Option<Point>) {
        let Some(pinned) = self.pinned.get_mut(node) else {
            return;
        };
        *pinned = at.is_some();
        if let Some(at) = at {
            self.pos[node] = at;
        }
        self.temperature = self.temperature.max(K / 4.0);
    }

    pub fn step(&mut self) {
        let n = self.pos.len();
        let mut disp = vec![[0.0f32; 2]; n];

        let tree = QuadTree::build(&self.pos);
        for (i, d) in disp.iter_mut().enumerate() {
            tree.repulsion(i, self.pos[i], d);
        }
        for &(a, b) in &self.edges {
            let (a, b) = (a as usize, b as usize);
            let d = [
                self.pos[a][0] - self.pos[b][0],
                self.pos[a][1] - self.pos[b][1],
            ];
            let dist = (d[0] * d[0] + d[1] * d[1]).sqrt().max(0.01);
            let f = dist / K;
            add(&mut disp[a], d, -f);
            add(&mut disp[b], d, f);
        }
        for ((p, f), &pinned) in self.pos.iter_mut().zip(&disp).zip(&self.pinned) {
            if pinned {
                continue;
            }
            let d = [f[0] - p[0] * GRAVITY, f[1] - p[1] * GRAVITY];
            let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
            if len > 0.0 {
                let k = len.min(self.temperature) / len;
                p[0] += d[0] * k;
                p[1] += d[1] * k;
            }
        }
        self.temperature *= COOLING;
    }
}

/// Quadtree con el centro de masas de cada región.
struct QuadTree {
    cells: Vec<Cell>,
}

struct Cell {
    center: Point,
    half: f32,
    mass: f32,
    com: Point,
    /// Hoja: el cuerpo que contiene (si `children` está vacío).
    body: Option<usize>,
    /// Índice del primer hijo; los cuatro son consecutivos (0: ninguno).
    children: u32,
}

impl QuadTree {
    fn build(pos: &[Point]) -> Self {
        let (mut min, mut max) = ([f32::MAX; 2], [f32::MIN; 2]);
        for q in pos {
            min = [min[0].min(q[0]), min[1].min(q[1])];
            max = [max[0].max(q[0]), max[1].max(q[1])];
        }
        let half = ((max[0] - min[0]).max(max[1] - min[1]) / 2.0).max(1.0) + 1.0;
        let center = [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0];
        let mut tree = Self {
            cells: Vec::with_capacity(pos.len() * 2),
        };
        tree.cells.push(Cell::new(center, half));
        for (i, &q) in pos.iter().enumerate() {
            tree.insert(0, i, q, pos);
        }
        tree
    }

    fn insert(&mut self, mut cell: usize, body: usize, q: Point, pos: &[Point]) {
        loop {
            let c = &mut self.cells[cell];
            c.com = [
                (c.com[0] * c.mass + q[0]) / (c.mass + 1.0),
                (c.com[1] * c.mass + q[1]) / (c.mass + 1.0),
            ];
            c.mass += 1.0;
            if c.children == 0 {
                match c.body {
                    None if c.mass == 1.0 => {
                        c.body = Some(body);
                        return;
                    }
                    // Puntos casi coincidentes: se quedan juntos en la hoja.
                    _ if c.half < 0.01 => return,
                    _ => {}
                }
                let (center, half, old) = (c.center, c.half / 2.0, c.body.take());
                let first = self.cells.len() as u32;
                self.cells[cell].children = first;
                for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    self.cells.push(Cell::new(
                        [center[0] + dx * half, center[1] + dy * half],
                        half,
                    ));
                }
                if let Some(old) = old {
                    let child = self.child(cell, pos[old]);
                    let c = &mut self.cells[child];
                    c.body = Some(old);
                    c.mass = 1.0;
                    c.com = pos[old];
                }
            }
            cell = self.child(cell, q);
        }
    }

    fn child(&self, cell: usize, q: Point) -> usize {
        let c = &self.cells[cell];
        let ix = usize::from(q[0] >= c.center[0]) + 2 * usize::from(q[1] >= c.center[1]);
        c.children as usize + ix
    }

    /// Suma a `acc` la repulsión que recibe el cuerpo `i` en `p`.
    fn repulsion(&self, i: usize, p: Point, acc: &mut Point) {
        let mut stack = vec![0usize];
        while let Some(cell) = stack.pop() {
            let c = &self.cells[cell];
            if c.mass == 0.0 || (c.children == 0 && c.body == Some(i) && c.mass == 1.0) {
                continue;
            }
            let mut d = [p[0] - c.com[0], p[1] - c.com[1]];
            let dist2 = d[0] * d[0] + d[1] * d[1];
            let far = (2.0 * c.half) * (2.0 * c.half) < THETA * THETA * dist2;
            if c.children != 0 && !far {
                stack.extend((0..4).map(|k| c.children as usize + k));
                continue;
            }
            if dist2 > RANGE * RANGE {
                continue;
            }
            let mut mass = c.mass;
            if c.body == Some(i) {
                mass -= 1.0; // hoja con puntos coincidentes que incluye a `i`
            }
            let mut dist2 = dist2;
            if dist2 < 1e-4 {
                // Superpuestos: separarlos en una dirección fija.
                let a = (i * 7 + cell) as f32;
                d = [a.cos(), a.sin()];
                dist2 = 1.0;
            }
            add(acc, d, mass * K * K / dist2.max(1.0));
        }
    }
}

impl Cell {
    fn new(center: Point, half: f32) -> Self {
        Self {
            center,
            half,
            mass: 0.0,
            com: center,
            body: None,
            children: 0,
        }
    }
}

/// `acc += dir * f` (con `dir` sin normalizar: `f` ya incluye `1/|dir|`).
fn add(acc: &mut Point, dir: Point, f: f32) {
    acc[0] += dir[0] * f;
    acc[1] += dir[1] * f;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::model::GraphNode;

    fn model(n: usize, edges: &[(u32, u32)]) -> GraphModel {
        GraphModel {
            nodes: (0..n)
                .map(|i| GraphNode {
                    path: VaultPath::parse(&format!("n{i}.md")).unwrap(),
                    title: String::new(),
                    degree: 0,
                    group: None,
                })
                .collect(),
            edges: edges.to_vec(),
            center: None,
            groups: Vec::new(),
        }
    }

    fn dist(l: &Layout, a: usize, b: usize) -> f32 {
        let (p, q) = (l.positions()[a], l.positions()[b]);
        ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt()
    }

    fn settle(l: &mut Layout) -> usize {
        let mut steps = 0;
        while !l.is_settled() {
            l.step();
            steps += 1;
            assert!(steps < 5_000, "no converge");
        }
        steps
    }

    #[test]
    fn linked_nodes_end_closer_than_unlinked() {
        // Dos triángulos unidos por una arista y un nodo suelto.
        let m = model(7, &[(0, 1), (1, 2), (0, 2), (3, 4), (4, 5), (3, 5), (2, 3)]);
        let mut l = Layout::new(&m, |_| None);
        settle(&mut l);
        assert!(l.positions().iter().flatten().all(|v| v.is_finite()));
        assert!(dist(&l, 0, 1) < dist(&l, 0, 4), "triángulos agrupados");
        assert!(dist(&l, 0, 1) > K * 0.3, "sin colapsar");
        // Determinista.
        let mut again = Layout::new(&m, |_| None);
        settle(&mut again);
        assert_eq!(l.positions(), again.positions());
    }

    #[test]
    fn seeds_pins_and_overlaps() {
        let m = model(3, &[(0, 1)]);
        // Todos en el mismo punto: se separan.
        let mut l = Layout::new(&m, |_| Some([5.0, 5.0]));
        settle(&mut l);
        assert!(dist(&l, 0, 2) > 1.0);
        // Un nodo fijado no se mueve; al soltarlo vuelve a participar.
        l.pin(0, Some([500.0, 0.0]));
        assert!(!l.is_settled());
        settle(&mut l);
        assert_eq!(l.positions()[0], [500.0, 0.0]);
        assert!(dist(&l, 0, 1) < dist(&l, 0, 2), "el enlazado le sigue");
        l.pin(0, None);
        settle(&mut l);
        assert!(l.positions()[0][0] < 500.0);
        l.pin(99, None); // índice inexistente: se ignora
    }
}
