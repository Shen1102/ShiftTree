//! T1: the squarified layout itself.

use treemap::{Rect, squarify};

fn close(a: Rect, b: Rect) -> bool {
    [a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h]
        .iter()
        .all(|d| d.abs() < 1e-3)
}

#[test]
fn the_published_example_comes_out_as_in_the_paper() {
    // Bruls, Huizing and van Wijk (2000), figure 3: sizes 6 6 4 3 2 2 1 in a 6 × 4 area.
    let got = squarify(
        &[6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0],
        Rect {
            x: 0.0,
            y: 0.0,
            w: 6.0,
            h: 4.0,
        },
    );
    let r = |x, y, w, h| Rect { x, y, w, h };
    let want = [
        r(0.0, 0.0, 3.0, 2.0),
        r(0.0, 2.0, 3.0, 2.0),
        r(3.0, 0.0, 12.0 / 7.0, 7.0 / 3.0),
        r(3.0 + 12.0 / 7.0, 0.0, 9.0 / 7.0, 7.0 / 3.0),
        r(3.0, 7.0 / 3.0, 1.2, 5.0 / 3.0),
        r(4.2, 7.0 / 3.0, 1.2, 5.0 / 3.0),
        r(5.4, 7.0 / 3.0, 0.6, 5.0 / 3.0),
    ];
    assert_eq!(got.len(), want.len());
    for (i, (g, w)) in got.iter().zip(&want).enumerate() {
        assert!(close(*g, *w), "tile {i}: got {g:?}, want {w:?}");
    }
}

#[test]
fn areas_match_sizes_and_tiles_fill_the_area_without_overlap() {
    let sizes = [500.0, 120.0, 120.0, 80.0, 33.0, 20.0, 9.0, 5.0, 1.0];
    let area = Rect {
        x: 10.0,
        y: 20.0,
        w: 300.0,
        h: 170.0,
    };
    let total: f64 = sizes.iter().sum();
    let got = squarify(&sizes, area);
    assert_eq!(got.len(), sizes.len());
    for (s, r) in sizes.iter().zip(&got) {
        let want = s / total * f64::from(area.w * area.h);
        assert!(
            (f64::from(r.w * r.h) - want).abs() < want * 1e-3 + 1e-3,
            "{r:?} for {s}"
        );
        assert!(r.x >= area.x - 1e-3 && r.y >= area.y - 1e-3);
        assert!(r.x + r.w <= area.x + area.w + 1e-3 && r.y + r.h <= area.y + area.h + 1e-3);
    }
    for (i, a) in got.iter().enumerate() {
        for b in &got[i + 1..] {
            let ox = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
            let oy = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
            assert!(ox <= 1e-3 || oy <= 1e-3, "{a:?} overlaps {b:?}");
        }
    }
}

#[test]
fn zero_sizes_get_empty_tiles_and_nothing_breaks() {
    let got = squarify(
        &[0.0, 0.0],
        Rect {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 10.0,
        },
    );
    assert_eq!(got.len(), 2);
    assert!(got.iter().all(|r| r.w * r.h == 0.0));
    assert!(squarify(&[], Rect::default()).is_empty());
}
