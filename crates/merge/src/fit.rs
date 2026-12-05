//! Least-squares straight lines.

/// `y = a + b·x`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub a: f64,
    pub b: f64,
}

impl Line {
    pub fn at(&self, x: f64) -> f64 {
        self.a + self.b * x
    }
}

/// The least-squares line through `points` and the largest distance of a point from
/// it (in `y`). `None` with fewer than two distinct `x`.
pub fn fit(points: &[(f64, f64)]) -> Option<(Line, f64)> {
    if points.len() < 2 {
        return None;
    }
    let n = points.len() as f64;
    let mx = points.iter().map(|p| p.0).sum::<f64>() / n;
    let my = points.iter().map(|p| p.1).sum::<f64>() / n;
    let sxx: f64 = points.iter().map(|p| (p.0 - mx).powi(2)).sum();
    if sxx == 0.0 {
        return None;
    }
    let sxy: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let b = sxy / sxx;
    let line = Line { a: my - b * mx, b };
    let residual = points
        .iter()
        .map(|p| (p.1 - line.at(p.0)).abs())
        .fold(0.0, f64::max);
    Some((line, residual))
}
