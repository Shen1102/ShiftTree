/// An axis-aligned rectangle in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn area(&self) -> f32 {
        self.w * self.h
    }
}

/// Splits `area` into one rectangle per size, each with area proportional to its
/// size, kept close to square (Bruls, Huizing and van Wijk, 2000). `sizes` must be
/// largest first; sizes of 0 get empty rectangles.
pub fn squarify(sizes: &[f64], area: Rect) -> Vec<Rect> {
    let mut out = vec![Rect::default(); sizes.len()];
    let total: f64 = sizes.iter().sum();
    if total <= 0.0 || area.w <= 0.0 || area.h <= 0.0 {
        return out;
    }
    // Work in f64 pixel areas so long rows don't drift.
    let scale = f64::from(area.w) * f64::from(area.h) / total;
    let (mut x, mut y) = (f64::from(area.x), f64::from(area.y));
    let (mut w, mut h) = (f64::from(area.w), f64::from(area.h));
    let mut start = 0;
    let n = sizes.iter().rposition(|&s| s > 0.0).map_or(0, |i| i + 1);
    while start < n {
        // The strip runs along the shorter side.
        let side = w.min(h);
        let mut end = start + 1;
        let mut sum = sizes[start] * scale;
        let mut best = worst(sizes[start] * scale, sizes[start] * scale, sum, side);
        while end < n {
            let s = sizes[end] * scale;
            let next = worst(sizes[start] * scale, s, sum + s, side);
            if next > best {
                break;
            }
            best = next;
            sum += s;
            end += 1;
        }
        let thick = if side > 0.0 { sum / side } else { 0.0 };
        let mut along = 0.0;
        for i in start..end {
            let len = if sum > 0.0 {
                sizes[i] * scale / sum * side
            } else {
                0.0
            };
            out[i] = if w >= h {
                // A column at the left.
                rect(x, y + along, thick, len)
            } else {
                // A row along the top.
                rect(x + along, y, len, thick)
            };
            along += len;
        }
        if w >= h {
            x += thick;
            w -= thick;
        } else {
            y += thick;
            h -= thick;
        }
        start = end;
    }
    out
}

/// The worst aspect ratio in a strip of total area `sum` laid along `side`,
/// whose largest and smallest areas are `max` and `min`.
fn worst(max: f64, min: f64, sum: f64, side: f64) -> f64 {
    let (s2, w2) = (sum * sum, side * side);
    (w2 * max / s2).max(s2 / (w2 * min))
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect {
        x: x as f32,
        y: y as f32,
        w: w.max(0.0) as f32,
        h: h.max(0.0) as f32,
    }
}
