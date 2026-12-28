//! Geometry-only ownership qualification for detector line rectangles.
//! No recognition, source lookup or table completion occurs here.
use super::{Budget, PixelBox};

#[derive(Clone, Copy)]
pub(super) struct CellInterior {
    /// Original partition rectangle (axis centers), retained for the existing
    /// strict interior requirement.
    pub(super) span: PixelBox,
    /// Clear interval between the complete observed separator bands.
    pub(super) clear: PixelBox,
}

pub(super) struct GroupedLines {
    pub(super) by_cell: Vec<Vec<PixelBox>>,
    pub(super) outside_count: usize,
}

fn interior(cell: CellInterior, b: PixelBox) -> bool {
    b.left > cell.span.left
        && b.right < cell.span.right
        && b.top > cell.span.top
        && b.bottom < cell.span.bottom
        && b.left >= cell.clear.left
        && b.right <= cell.clear.right
        && b.top >= cell.clear.top
        && b.bottom <= cell.clear.bottom
}
fn disjoint(a: PixelBox, b: PixelBox) -> bool {
    a.right <= b.left || a.left >= b.right || a.bottom <= b.top || a.top >= b.bottom
}

/// Validate every detector box before recognition. Lines which provably don't
/// intersect any observed outer separator pixel are outside this table and
/// consume no crop budget. A line intersecting the enclosure must be wholly
/// inside exactly one clear cell. Order vertically disjoint lines by their
/// source coordinates, independent of detector emission order.
pub(super) fn group_lines(
    width: u32,
    height: u32,
    enclosure: PixelBox,
    cells: &[CellInterior],
    boxes: Vec<PixelBox>,
    crop_limit: usize,
    budget: Budget<'_>,
) -> Result<GroupedLines, &'static str> {
    let mut by_cell = vec![Vec::<PixelBox>::new(); cells.len()];
    let mut outside_count = 0usize;
    let mut crop = 0usize;
    for b in boxes {
        if budget.expired() {
            return Err("deadline");
        }
        if b.left >= b.right || b.top >= b.bottom || b.right > width || b.bottom > height {
            return Err("invalid_line_box");
        }
        if disjoint(enclosure, b) {
            outside_count += 1;
            continue;
        }
        let mut owners = cells.iter().enumerate().filter(|(_, c)| interior(**c, b));
        let (i, _) = owners.next().ok_or("unowned_or_crossing_line")?;
        if owners.next().is_some() {
            return Err("ambiguous_cell_owner");
        }
        let area = (b.right - b.left) as usize;
        let area = area
            .checked_mul((b.bottom - b.top) as usize)
            .ok_or("crop_limit")?;
        crop = crop
            .checked_add(area)
            .filter(|&n| n <= crop_limit)
            .ok_or("crop_limit")?;
        by_cell[i].push(b);
    }
    for lines in &mut by_cell {
        if budget.expired() {
            return Err("deadline");
        }
        lines.sort_unstable_by_key(|b| (b.top, b.left, b.bottom, b.right));
        if lines.windows(2).any(|p| p[0].bottom > p[1].top) {
            return Err("ambiguous_cell_line_order");
        }
    }
    Ok(GroupedLines {
        by_cell,
        outside_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    fn b(left: u32, top: u32, right: u32, bottom: u32) -> PixelBox {
        PixelBox {
            left,
            top,
            right,
            bottom,
        }
    }
    fn budget() -> Budget<'static> {
        Budget {
            scope: "fixture",
            deadline: Instant::now() + Duration::from_secs(2),
        }
    }
    fn cells() -> [CellInterior; 2] {
        [
            CellInterior {
                span: b(20, 20, 80, 80),
                clear: b(23, 23, 77, 77),
            },
            CellInterior {
                span: b(80, 20, 140, 80),
                clear: b(83, 23, 137, 77),
            },
        ]
    }
    fn run(lines: Vec<PixelBox>, limit: usize) -> Result<GroupedLines, &'static str> {
        group_lines(
            160,
            160,
            b(18, 18, 143, 83),
            &cells(),
            lines,
            limit,
            budget(),
        )
    }

    #[test]
    fn source_disjoint_lines_are_not_table_crops_and_order_is_geometric() {
        let inside1 = b(30, 30, 60, 36);
        let inside2 = b(30, 48, 60, 54);
        let other = b(90, 30, 120, 36);
        let r = run(
            vec![
                b(10, 1, 150, 17),
                inside2,
                b(1, 30, 18, 36),
                other,
                b(10, 83, 150, 90),
                inside1,
            ],
            540,
        )
        .unwrap();
        assert_eq!(r.outside_count, 3);
        assert_eq!(r.by_cell, vec![vec![inside1, inside2], vec![other]]);
    }
    #[test]
    fn all_disjoint_does_not_invent_any_observed_cell() {
        let r = run(vec![b(1, 1, 12, 12), b(143, 23, 150, 31)], 0).unwrap();
        assert_eq!(r.outside_count, 2);
        assert!(r.by_cell.iter().all(Vec::is_empty));
    }
    #[test]
    fn actual_outer_and_inner_rule_pixels_are_not_ignored_or_owned() {
        for line in [
            b(1, 1, 30, 19),
            b(19, 30, 30, 36),
            b(21, 30, 50, 36),
            b(30, 30, 78, 36),
            b(70, 30, 90, 36),
        ] {
            assert_eq!(
                run(vec![line], 5000).err(),
                Some("unowned_or_crossing_line")
            );
        }
    }
    #[test]
    fn invalid_outside_and_overlapping_inside_are_refused_atomically() {
        assert_eq!(run(vec![b(9, 9, 8, 10)], 0).err(), Some("invalid_line_box"));
        assert_eq!(
            run(vec![b(155, 155, 161, 160)], 0).err(),
            Some("invalid_line_box")
        );
        assert_eq!(
            run(vec![b(30, 30, 60, 36), b(30, 34, 61, 40)], 1000).err(),
            Some("ambiguous_cell_line_order")
        );
        assert_eq!(run(vec![b(30, 30, 60, 36)], 179).err(), Some("crop_limit"));
        let c = cells()[0];
        assert_eq!(
            group_lines(
                160,
                160,
                b(18, 18, 143, 83),
                &[c, c],
                vec![b(30, 30, 60, 36)],
                1000,
                budget()
            )
            .err(),
            Some("ambiguous_cell_owner")
        );
    }
    #[test]
    fn expired_budget_never_returns_a_partial_group() {
        let expired = Budget {
            scope: "fixture",
            deadline: Instant::now(),
        };
        assert_eq!(
            group_lines(
                160,
                160,
                b(18, 18, 143, 83),
                &cells(),
                vec![b(30, 30, 60, 36)],
                1000,
                expired
            )
            .err(),
            Some("deadline")
        );
    }
}
