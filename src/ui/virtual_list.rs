//! Índice de alturas para listas virtualizadas (líneas del editor, bloques
//! de la vista previa).
//!
//! Solo se maquetan los elementos visibles; del resto se conoce una altura
//! estimada que se sustituye por la real la primera vez que se ven. Las sumas
//! prefijas permiten saber en O(log n) qué elemento hay en una coordenada y
//! se recalculan (O(n), sin asignaciones) solo cuando alguna altura cambia.

#[derive(Debug, Default, Clone)]
pub struct HeightIndex {
    heights: Vec<f32>,
    /// `tops[i]` = suma de las alturas anteriores a `i`; `tops[len]` = total.
    tops: Vec<f32>,
    dirty: bool,
}

impl HeightIndex {
    pub fn reset(&mut self, heights: impl IntoIterator<Item = f32>) {
        self.heights.clear();
        self.heights.extend(heights);
        self.dirty = true;
    }

    pub fn len(&self) -> usize {
        self.heights.len()
    }

    pub fn is_empty(&self) -> bool {
        self.heights.is_empty()
    }

    /// Sustituye `removed` elementos desde `at` por los de `inserted`.
    pub fn splice(&mut self, at: usize, removed: usize, inserted: impl IntoIterator<Item = f32>) {
        let at = at.min(self.heights.len());
        let end = (at + removed).min(self.heights.len());
        self.heights.splice(at..end, inserted);
        self.dirty = true;
    }

    pub fn get(&self, i: usize) -> f32 {
        self.heights.get(i).copied().unwrap_or(0.0)
    }

    pub fn set(&mut self, i: usize, height: f32) {
        if let Some(h) = self.heights.get_mut(i)
            && (*h - height).abs() > 0.01
        {
            *h = height;
            self.dirty = true;
        }
    }

    fn ensure(&mut self) {
        if !self.dirty && self.tops.len() == self.heights.len() + 1 {
            return;
        }
        self.tops.clear();
        self.tops.reserve(self.heights.len() + 1);
        let mut y = 0.0;
        self.tops.push(0.0);
        for h in &self.heights {
            y += h;
            self.tops.push(y);
        }
        self.dirty = false;
    }

    pub fn top(&mut self, i: usize) -> f32 {
        self.ensure();
        self.tops[i.min(self.heights.len())]
    }

    pub fn total(&mut self) -> f32 {
        self.ensure();
        self.tops.last().copied().unwrap_or(0.0)
    }

    /// Elemento que contiene la coordenada `y` (acotado a los extremos).
    pub fn index_at(&mut self, y: f32) -> usize {
        self.ensure();
        if self.heights.is_empty() {
            return 0;
        }
        let i = self.tops.partition_point(|top| *top <= y);
        i.saturating_sub(1).min(self.heights.len() - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_sums_and_lookup() {
        let mut h = HeightIndex::default();
        h.reset([10.0, 20.0, 30.0]);
        assert_eq!(h.total(), 60.0);
        assert_eq!(h.top(2), 30.0);
        assert_eq!(h.index_at(-5.0), 0);
        assert_eq!(h.index_at(10.0), 1);
        assert_eq!(h.index_at(29.9), 1);
        assert_eq!(h.index_at(500.0), 2);
        h.splice(1, 1, [5.0, 5.0]);
        assert_eq!(h.len(), 4);
        assert_eq!(h.total(), 50.0);
        h.set(0, 0.0);
        assert_eq!(
            h.index_at(0.0),
            1,
            "un elemento de altura 0 no ocupa espacio"
        );
    }
}
