//! The row of PC boxes in the settings window: where each box is and what a drag does.
//! No OS calls, so it runs under `cargo test`. Units are pixels at 96 dpi, from the row's left edge.

pub const H: i32 = 56;
const GAP: i32 = 8;
const MAX_W: i32 = 104;

/// Boxes shrink when the row is too narrow for all of them.
pub fn width(n: usize, row: i32) -> i32 {
    let n = n.max(1) as i32;
    MAX_W.min((row - GAP * (n - 1)) / n).max(1)
}

/// Left edge of box `i`; the boxes are centred in the row.
pub fn left(i: usize, n: usize, row: i32) -> i32 {
    let (w, n) = (width(n, row), n as i32);
    (row - (n * w + (n - 1) * GAP)) / 2 + i as i32 * (w + GAP)
}

/// The box under the point, if any.
pub fn hit(x: i32, y: i32, n: usize, row: i32) -> Option<usize> {
    let w = width(n, row);
    (0..n).find(|&i| (0..H).contains(&y) && (left(i, n, row)..left(i, n, row) + w).contains(&x))
}

/// The position a box dragged to `x` takes: the nearest one, also beyond either end of the row.
pub fn slot(x: i32, n: usize, row: i32) -> usize {
    if n == 0 { return 0 }
    (x - left(0, n, row) + GAP / 2).div_euclid(width(n, row) + GAP).clamp(0, n as i32 - 1) as usize
}

/// Moves one PC to another position; the others keep their order.
pub fn mv<T>(v: &mut Vec<T>, from: usize, to: usize) {
    if from < v.len() && to < v.len() && from != to {
        let t = v.remove(from);
        v.insert(to, t);
    }
}

#[test]
fn drag_reorders_what_is_saved() {
    let row = 456;
    // Three boxes of 104 with gaps of 8, centred: they start at 64, 176 and 288.
    assert_eq!([left(0, 3, row), left(1, 3, row), left(2, 3, row)], [64, 176, 288]);
    assert_eq!((hit(64, 0, 3, row), hit(167, 55, 3, row), hit(180, 10, 3, row)), (Some(0), Some(0), Some(1)));
    assert_eq!((hit(170, 10, 3, row), hit(63, 10, 3, row), hit(70, 56, 3, row), hit(70, -1, 3, row)), (None, None, None, None));
    assert_eq!((slot(-500, 3, row), slot(100, 3, row), slot(230, 3, row), slot(9000, 3, row)), (0, 0, 1, 2));
    assert_eq!((slot(5, 0, row), hit(5, 5, 0, row)), (0, None));
    // Six PCs do not fit at full width: the boxes shrink and stay inside the row.
    assert_eq!(width(6, row), 69);
    assert!(left(0, 6, row) >= 0 && left(5, 6, row) + width(6, row) <= row);

    // Dragging the first PC onto the third position, then saving.
    let mut pcs: Vec<String> = ["10.0.0.1", "10.0.0.2", "10.0.0.3"].map(String::from).into();
    let from = hit(70, 10, pcs.len(), row).unwrap();
    let to = slot(300, pcs.len(), row);
    mv(&mut pcs, from, to);
    assert_eq!(pcs, ["10.0.0.2", "10.0.0.3", "10.0.0.1"]);
    let saved = crate::config::text(&crate::config::new_key(), &pcs, "10.0.0.1", false);
    assert_eq!(crate::config::fields(&saved)[1].as_deref(), Some("10.0.0.2 10.0.0.3 10.0.0.1"));
    let me = crate::config::parse(&saved, Some("10.0.0.1"), |_| None).unwrap();
    assert_eq!((me.me, me.master), (2, 2));
    // Out of range or no move: nothing changes.
    mv(&mut pcs, 0, 0);
    mv(&mut pcs, 0, 3);
    mv(&mut pcs, 7, 0);
    assert_eq!(pcs, ["10.0.0.2", "10.0.0.3", "10.0.0.1"]);
}
