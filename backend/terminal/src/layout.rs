//! Where the views go: each view is a box of a title row, a row of
//! orientation letters above and below its image and a column of letters
//! on each side. The views share one scale (the same millimetres per cell),
//! in a row, a column or two rows, whichever shows them largest; in a row,
//! a view shorter than the others is in the middle of the row's height. Or,
//! when asked, three views in a grid whose fourth cell is left to a panel.

use crate::screen::Rect;

/// Rows and columns of a box around its image.
pub const BOX_ROWS: usize = 3;
pub const BOX_COLS: usize = 2;
/// Columns or rows between two boxes.
pub const GAP: usize = 1;

/// A view on the screen: its box and the cells of its image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewBox {
    /// Index of the view in the list given to `arrange`.
    pub view: usize,
    pub frame: Rect,
    pub image: Rect,
}

/// The physical size of a view (mm, any unit as long as all views share it).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Extent {
    pub w: f64,
    pub h: f64,
}

/// Arrange views of `extents` in `area`. `cell_aspect` is the width of a
/// cell over its height (about 0.5); `rows_of` lists the arrangements tried
/// (rows of view indices). None when not even one cell per view fits.
pub fn arrange_in(area: Rect, extents: &[Extent], cell_aspect: f64, arrangements: &[Vec<Vec<usize>>]) -> Option<Vec<ViewBox>> {
    let mut best: Option<(f64, Vec<ViewBox>)> = None;
    for rows in arrangements {
        if let Some(boxes) = place(area, extents, cell_aspect, rows) {
            let shown: f64 = boxes.iter().map(|b| (b.image.w * b.image.h) as f64).sum();
            if best.as_ref().is_none_or(|(a, _)| shown > *a) {
                best = Some((shown, boxes));
            }
        }
    }
    best.map(|(_, b)| b)
}

/// The arrangements worth trying for `n` views.
pub fn arrangements(n: usize) -> Vec<Vec<Vec<usize>>> {
    match n {
        0 => Vec::new(),
        1 => vec![vec![vec![0]]],
        2 => vec![vec![vec![0, 1]], vec![vec![0], vec![1]]],
        _ => vec![vec![vec![0, 1, 2]], vec![vec![0, 1], vec![2]], vec![vec![0], vec![1], vec![2]]],
    }
}

/// The arrangements worth trying for the `n` views of each of two files
/// (`--compare`, the first file's views numbered first): a row for each
/// file, or a row for each view with the two files side by side.
pub fn compared(n: usize) -> Vec<Vec<Vec<usize>>> {
    if n == 0 {
        return Vec::new();
    }
    let rows_per_file = vec![(0..n).collect(), (n..2 * n).collect()];
    let side_by_side = (0..n).map(|i| vec![i, n + i]).collect();
    vec![rows_per_file, side_by_side]
}

/// The views in one row (the quick look).
pub fn row(n: usize) -> Vec<Vec<Vec<usize>>> {
    vec![vec![(0..n).collect()]]
}

/// Three views in a grid, at one scale: the first top left, the second top
/// right, the third bottom left, each in the middle of its cell, the grid
/// in the middle of the width. Also the cell left free, bottom right, up to
/// the right edge of `area`: where a panel goes, without taking a column of
/// its own from the views. None unless there are three views and at least a
/// cell for each.
pub fn grid(area: Rect, extents: &[Extent], cell_aspect: f64) -> Option<(Vec<ViewBox>, Rect)> {
    let [e0, e1, e2] = extents else { return None };
    let (fixed_w, fixed_h) = (2 * BOX_COLS + GAP, 2 * BOX_ROWS + GAP);
    let avail_w = area.w.checked_sub(fixed_w)? as f64;
    let avail_h = area.h.checked_sub(fixed_h)? as f64;
    // Cells per mm across: the two columns in the width, the two rows in the height.
    let k = (avail_w / (e0.w.max(e2.w) + e1.w)).min(avail_h / ((e0.h.max(e1.h) + e2.h) * cell_aspect));
    if !(k.is_finite() && k > 0.0) {
        return None;
    }
    let size = |e: &Extent| (((e.w * k + 1e-9).floor() as usize).max(1), ((e.h * k * cell_aspect + 1e-9).floor() as usize).max(1));
    let sizes = [size(e0), size(e1), size(e2)];
    let (left_w, right_w) = (sizes[0].0.max(sizes[2].0), sizes[1].0);
    let (top_h, bottom_h) = (sizes[0].1.max(sizes[1].1), sizes[2].1);
    if left_w + right_w + fixed_w > area.w || top_h + bottom_h + fixed_h > area.h {
        return None;
    }
    let x0 = area.x + (area.w - (left_w + right_w + fixed_w)) / 2;
    let x1 = x0 + left_w + BOX_COLS + GAP;
    let y1 = area.y + top_h + BOX_ROWS + GAP;
    // A view in the middle of its cell: its box as wide as the view (the
    // title stays over the image) and as tall as the row.
    let cell = |view: usize, x: usize, y: usize, cell_w: usize, cell_h: usize| {
        let (w, h) = sizes[view];
        let left = x + (cell_w - w) / 2;
        ViewBox {
            view,
            frame: Rect { x: left, y, w: w + BOX_COLS, h: cell_h + BOX_ROWS },
            image: Rect { x: left + 1, y: y + 2 + (cell_h - h) / 2, w, h },
        }
    };
    let boxes = vec![cell(0, x0, area.y, left_w, top_h), cell(1, x1, area.y, right_w, top_h), cell(2, x0, y1, left_w, bottom_h)];
    let free = Rect { x: x1, y: y1, w: area.x + area.w - x1, h: bottom_h + BOX_ROWS };
    Some((boxes, free))
}

fn place(area: Rect, extents: &[Extent], cell_aspect: f64, rows: &[Vec<usize>]) -> Option<Vec<ViewBox>> {
    let n_rows = rows.len();
    let fixed_h = BOX_ROWS * n_rows + GAP * n_rows.saturating_sub(1);
    let avail_h = area.h.checked_sub(fixed_h)? as f64;
    // Cells per mm across: limited by the widest row, then by the height.
    let mut k = f64::INFINITY;
    for r in rows {
        let fixed_w = BOX_COLS * r.len() + GAP * r.len().saturating_sub(1);
        let avail_w = area.w.checked_sub(fixed_w)? as f64;
        let sum: f64 = r.iter().map(|&v| extents[v].w).sum();
        k = k.min(avail_w / sum);
    }
    let tallest: f64 = rows.iter().map(|r| r.iter().map(|&v| extents[v].h).fold(0.0, f64::max)).sum();
    k = k.min(avail_h / (tallest * cell_aspect));
    if !(k.is_finite() && k > 0.0) {
        return None;
    }
    // At least one cell each (a line of voxels keeps one row).
    let size = |v: usize| {
        let w = ((extents[v].w * k + 1e-9).floor() as usize).max(1);
        let h = ((extents[v].h * k * cell_aspect + 1e-9).floor() as usize).max(1);
        (w, h)
    };
    let total_h: usize = rows.iter().map(|r| r.iter().map(|&v| size(v).1).max().unwrap_or(0)).sum::<usize>() + fixed_h;
    let too_wide = rows.iter().any(|r| r.iter().map(|&v| size(v).0 + BOX_COLS).sum::<usize>() + GAP * r.len().saturating_sub(1) > area.w);
    if total_h > area.h || too_wide {
        return None;
    }
    let mut boxes = Vec::new();
    let mut y = area.y;
    for r in rows {
        let row_h = r.iter().map(|&v| size(v).1).max().unwrap_or(0) + BOX_ROWS;
        let row_w: usize = r.iter().map(|&v| size(v).0 + BOX_COLS).sum::<usize>() + GAP * r.len().saturating_sub(1);
        let mut x = area.x + (area.w - row_w) / 2;
        for &v in r {
            let (w, h) = size(v);
            let frame = Rect { x, y, w: w + BOX_COLS, h: row_h };
            // A view shorter than its row is in the middle of it.
            let down = (row_h - BOX_ROWS - h) / 2;
            boxes.push(ViewBox { view: v, frame, image: Rect { x: x + 1, y: y + 2 + down, w, h } });
            x += w + BOX_COLS + GAP;
        }
        y += row_h + GAP;
    }
    boxes.sort_by_key(|b| b.view);
    Some(boxes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(w: usize, h: usize) -> Rect {
        Rect { x: 0, y: 0, w, h }
    }

    const BRAIN: [Extent; 3] = [Extent { w: 180.0, h: 150.0 }, Extent { w: 220.0, h: 150.0 }, Extent { w: 180.0, h: 220.0 }];

    #[test]
    fn same_scale_and_aspect() {
        let boxes = arrange_in(area(200, 60), &BRAIN, 0.5, &arrangements(3)).unwrap();
        assert_eq!(boxes.len(), 3);
        // One scale: widths follow the physical widths, heights the heights.
        let ratio = |b: &ViewBox, e: &Extent| b.image.w as f64 / e.w;
        let r0 = ratio(&boxes[0], &BRAIN[0]);
        for (b, e) in boxes.iter().zip(&BRAIN) {
            assert!((ratio(b, e) - r0).abs() / r0 < 0.03, "{boxes:?}");
            // A cell is twice as tall as wide: rows are half the columns per mm.
            let aspect = b.image.w as f64 / (2.0 * b.image.h as f64);
            assert!((aspect - e.w / e.h).abs() < 0.1 * e.w / e.h + 0.1, "{b:?} {e:?}");
        }
        // Everything inside the area, boxes apart.
        for b in &boxes {
            assert!(b.frame.x + b.frame.w <= 200 && b.frame.y + b.frame.h <= 60);
            assert!(b.frame.contains(b.image.x, b.image.y));
        }
    }

    #[test]
    fn short_views_are_in_the_middle_of_their_row() {
        let boxes = arrange_in(area(200, 60), &BRAIN, 0.5, &row(3)).unwrap();
        let tallest = boxes.iter().map(|b| b.image.h).max().unwrap();
        for b in &boxes {
            // The same room above and below (one row more below when odd),
            // under the title and the row of letters.
            let above = b.image.y - (b.frame.y + 2);
            let below = b.frame.y + b.frame.h - 1 - (b.image.y + b.image.h);
            assert!(above + below == tallest - b.image.h && (below == above || below == above + 1), "{b:?}");
            assert_eq!((b.frame.y, b.frame.h), (0, tallest + BOX_ROWS));
        }
        assert!(boxes[2].image.h > boxes[0].image.h && boxes[0].image.y > 2, "the coronal view is shorter and lower: {boxes:?}");
    }

    #[test]
    fn three_views_in_a_grid_and_a_cell_left_free() {
        let (boxes, free) = grid(area(120, 58), &BRAIN, 0.5).unwrap();
        let [c, s, a] = boxes[..] else { panic!("{boxes:?}") };
        assert_eq!((c.view, s.view, a.view), (0, 1, 2));
        // The first two side by side at the top, the third under the first.
        assert!(c.frame.y == 0 && s.frame.y == 0 && c.frame.x + c.frame.w < s.frame.x, "{boxes:?}");
        assert!(a.frame.y > c.frame.y + c.frame.h && a.frame.x + a.frame.w < s.frame.x, "{boxes:?}");
        // One scale, as in a row.
        let ratio = |b: &ViewBox, e: &Extent| b.image.w as f64 / e.w;
        for (b, e) in boxes.iter().zip(&BRAIN) {
            assert!((ratio(b, e) - ratio(&c, &BRAIN[0])).abs() / ratio(&c, &BRAIN[0]) < 0.03, "{boxes:?}");
            assert!(b.frame.x + b.frame.w <= 120 && b.frame.y + b.frame.h <= 58);
            // The box hugs its image: the title is over the image's first column.
            assert_eq!((b.frame.x + 1, b.frame.w), (b.image.x, b.image.w + BOX_COLS));
            assert!(b.image.y >= b.frame.y + 2 && b.image.y + b.image.h < b.frame.y + b.frame.h);
        }
        // The cell left free: beside the third view, under the second, to
        // the right edge; no view in it.
        assert_eq!((free.x, free.y, free.x + free.w), (s.frame.x, a.frame.y, 120));
        assert_eq!(free.h, a.frame.h);
        for b in &boxes {
            let apart = b.frame.x + b.frame.w <= free.x || b.frame.y + b.frame.h <= free.y;
            assert!(apart, "{b:?} in {free:?}");
        }
        // The same grid in an area elsewhere on the screen.
        let (moved, free_moved) = grid(Rect { x: 7, y: 3, w: 120, h: 58 }, &BRAIN, 0.5).unwrap();
        assert_eq!((moved[2].image.x, moved[2].image.y, free_moved.x, free_moved.y), (a.image.x + 7, a.image.y + 3, free.x + 7, free.y + 3));
        // A T1 of 0.88 mm (188 × 256 × 190 voxels) in a terminal of 120 × 60
        // with its panel open: the axial view of 42 × 29 cells in the grid,
        // against 31 × 21 in a row beside a panel of 40 columns.
        let t1 = [Extent { w: 165.44, h: 167.2 }, Extent { w: 225.28, h: 167.2 }, Extent { w: 165.44, h: 225.28 }];
        let (in_grid, free) = grid(area(120, 58), &t1, 0.5).unwrap();
        let beside = arrange_in(area(79, 58), &t1, 0.5, &arrangements(3)).unwrap();
        assert_eq!(((in_grid[2].image.w, in_grid[2].image.h), (beside[2].image.w, beside[2].image.h)), ((42, 29), (31, 21)));
        assert!(free.w >= 48 && free.h >= 29, "room for the panel: {free:?}");
        // Not three views, or no room: no grid.
        assert!(grid(area(120, 58), &BRAIN[..2], 0.5).is_none());
        assert!(grid(area(10, 5), &BRAIN, 0.5).is_none() && grid(area(0, 0), &BRAIN, 0.5).is_none());
        let small = grid(area(12, 9), &BRAIN, 0.5).unwrap().0;
        assert!(small.iter().all(|b| b.image.w >= 1 && b.image.h >= 1 && b.frame.x + b.frame.w <= 12 && b.frame.y + b.frame.h <= 9), "{small:?}");
    }

    #[test]
    fn narrow_terminals_stack_views() {
        let boxes = arrange_in(area(60, 80), &BRAIN, 0.5, &arrangements(3)).unwrap();
        assert!(boxes.iter().any(|b| b.frame.y > 0), "not all in one row: {boxes:?}");
        let row = arrange_in(area(60, 80), &BRAIN, 0.5, &row(3)).unwrap();
        assert!(row.iter().all(|b| b.frame.y == 0));
    }

    #[test]
    fn tiny_and_degenerate() {
        assert!(arrange_in(area(1, 1), &BRAIN, 0.5, &arrangements(3)).is_none());
        assert!(arrange_in(area(10, 5), &BRAIN, 0.5, &arrangements(3)).is_none());
        assert!(arrange_in(area(0, 0), &BRAIN, 0.5, &arrangements(3)).is_none());
        let one = arrange_in(area(12, 6), &BRAIN[..1], 0.5, &arrangements(1)).unwrap();
        assert!(one[0].image.w >= 1 && one[0].image.h >= 1);
        // A line of voxels still gets one row.
        let line = [Extent { w: 500.0, h: 1.0 }];
        let b = arrange_in(area(100, 30), &line, 0.5, &arrangements(1)).unwrap();
        assert_eq!((b[0].image.w, b[0].image.h), (98, 1));
        // Huge terminals are fine.
        let big = arrange_in(area(500, 200), &BRAIN, 0.5, &arrangements(3)).unwrap();
        assert!(big.iter().all(|b| b.frame.x + b.frame.w <= 500 && b.frame.y + b.frame.h <= 200));
    }
}
