//! Table readout is source-raster evidence, not complete table text.
//! The existing detector supplies line rectangles; the existing recognizer
//! borrows only admitted line rows. Unknown/partial cell text is never promoted
//! to a completed PDF or AST table. PDF source binding is the parent API's job.
use super::table_ownership::{group_lines, CellInterior};
use super::{valid_id, Budget, Detector, Limits, LineRaster, PixelBox, Raster, Recognizer};
use crate::pdf::raster_table_topology::{Disposition, TableEvidence};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TableReadoutStatus {
    GeometryUnresolved,
    /// We observed these exact lines; no completeness or table intent claim.
    ObservedLines,
    Refused(&'static str),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObservedCellLine {
    pub rect: PixelBox,
    pub text: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableCellReadout {
    geometry: TableEvidence,
    status: TableReadoutStatus,
    // None means unobserved, not an empty cell.
    lines: Vec<Option<Vec<ObservedCellLine>>>,
    detector: Option<String>,
    recognizer: Option<String>,
    outside_line_count: Option<usize>,
}
impl TableCellReadout {
    pub fn geometry(&self) -> &TableEvidence {
        &self.geometry
    }
    pub fn status(&self) -> &TableReadoutStatus {
        &self.status
    }
    /// Ordered as geometry.spans(). No cell or table is known complete.
    pub fn observed_lines(&self) -> &[Option<Vec<ObservedCellLine>>] {
        &self.lines
    }
    pub fn detector_identity(&self) -> Option<&str> {
        self.detector.as_deref()
    }
    pub fn recognizer_identity(&self) -> Option<&str> {
        self.recognizer.as_deref()
    }
    /// Validated lines provably disjoint from the actual rule enclosure.
    /// None means full ownership classification was not completed.
    pub fn outside_line_count(&self) -> Option<usize> {
        self.outside_line_count
    }
    pub fn receipt_term(&self) -> wirefold::codec::syntax::SyntaxTerm {
        use wirefold::codec::syntax::{Atom, SyntaxTerm as T};
        let txt = |v: &str| T::B(Atom::Str(v.into()));
        let num = |v: u32| T::B(Atom::Num(v.to_string()));
        let (status, reason) = match self.status {
            TableReadoutStatus::GeometryUnresolved => ("geometry_unresolved", T::Unknown),
            TableReadoutStatus::ObservedLines => ("observed_lines_not_complete", T::Unknown),
            TableReadoutStatus::Refused(r) => ("refused", txt(r)),
        };
        let cells = if self.geometry.disposition() == Disposition::EnclosedCandidate {
            T::Fourth(
                self.lines
                    .iter()
                    .map(|cell| {
                        let found = match cell {
                            Some(lines) => T::Fourth(
                                lines
                                    .iter()
                                    .map(|l| {
                                        T::Bu(vec![
                                            (
                                                "pixel_rect".into(),
                                                T::Fourth(vec![
                                                    num(l.rect.left),
                                                    num(l.rect.top),
                                                    num(l.rect.right),
                                                    num(l.rect.bottom),
                                                ]),
                                            ),
                                            ("text".into(), txt(&l.text)),
                                        ])
                                    })
                                    .collect(),
                            ),
                            None => T::Unknown,
                        };
                        T::Bu(vec![
                            ("observed_lines".into(), found),
                            ("cell_content_complete".into(), T::Unknown),
                        ])
                    })
                    .collect(),
            )
        } else {
            T::Unknown
        };
        T::Bu(vec![
            (
                "schema".into(),
                txt("superdocuments.raster_table_readout.v1"),
            ),
            ("geometry".into(), self.geometry.receipt_term()),
            ("status".into(), txt(status)),
            ("reason".into(), reason),
            (
                "detector".into(),
                self.detector.as_deref().map_or(T::Unknown, txt),
            ),
            (
                "recognizer".into(),
                self.recognizer.as_deref().map_or(T::Unknown, txt),
            ),
            (
                "outside_line_count".into(),
                self.outside_line_count
                    .map_or(T::Unknown, |n| T::B(Atom::Num(n.to_string()))),
            ),
            ("cells".into(), cells),
            ("table_content_complete".into(), T::Unknown),
            ("table_semantics".into(), T::Unknown),
        ])
    }
}
fn view<'a>(r: &Raster<'a>) -> Raster<'a> {
    Raster {
        width: r.width,
        height: r.height,
        channels: r.channels,
        pixels: r.pixels,
    }
}
/// This bridge is crate-private. Call only with an actually admitted source
/// raster; it verifies the geometry's exact raster digest before any stage.
pub(super) fn read_table_candidate(
    raster: Raster<'_>,
    geometry: TableEvidence,
    detector: &mut dyn Detector,
    recognizer: &mut dyn Recognizer,
    limits: Limits,
    budget: Budget<'_>,
) -> TableCellReadout {
    let mut out = TableCellReadout {
        lines: vec![None; geometry.spans().len()],
        geometry,
        status: TableReadoutStatus::GeometryUnresolved,
        detector: None,
        recognizer: None,
        outside_line_count: None,
    };
    if budget.expired() {
        out.status = TableReadoutStatus::Refused("deadline");
        return out;
    }
    if !out.geometry.matches_raster(&raster) {
        out.status = TableReadoutStatus::Refused("raster_identity");
        return out;
    }
    if out.geometry.disposition() != Disposition::EnclosedCandidate {
        return out;
    }
    let attempt = (|| {
        if limits.lines_per_page == 0
            || limits.lines_per_page > 2048
            || limits.pixels_per_page == 0
            || limits.pixels_per_page > 16_000_000
            || (raster.width as usize)
                .checked_mul(raster.height as usize)
                .is_none_or(|n| n > limits.pixels_per_page)
            || limits.crop_pixels_per_page > 64_000_000
            || limits.output_bytes > 16 << 20
        {
            return Err("limits");
        }
        let det_id = detector.identity().to_owned();
        let rec_id = recognizer.identity().to_owned();
        if !valid_id(&det_id) || !valid_id(&rec_id) {
            return Err("model_identity");
        }
        out.detector = Some(det_id);
        out.recognizer = Some(rec_id);
        let boxes = detector
            .detect(view(&raster), limits.lines_per_page, budget)
            .map_err(|_| "detector_failed")?;
        if budget.expired() {
            return Err("deadline");
        }
        if boxes.is_empty() || boxes.len() > limits.lines_per_page {
            return Err("line_count");
        }
        let rows = out.geometry.row_bands();
        let cols = out.geometry.col_bands();
        let enclosure = PixelBox {
            left: cols.first().ok_or("geometry_bands")?.start,
            right: cols.last().ok_or("geometry_bands")?.end,
            top: rows.first().ok_or("geometry_bands")?.start,
            bottom: rows.last().ok_or("geometry_bands")?.end,
        };
        let interiors: Vec<_> = out
            .geometry
            .spans()
            .iter()
            .map(|s| {
                Ok(CellInterior {
                    span: s.rect,
                    clear: PixelBox {
                        left: cols.get(s.col_start).ok_or("geometry_bands")?.end,
                        right: cols.get(s.col_end).ok_or("geometry_bands")?.start,
                        top: rows.get(s.row_start).ok_or("geometry_bands")?.end,
                        bottom: rows.get(s.row_end).ok_or("geometry_bands")?.start,
                    },
                })
            })
            .collect::<Result<_, &'static str>>()?;
        let grouped = group_lines(
            raster.width,
            raster.height,
            enclosure,
            &interiors,
            boxes,
            limits.crop_pixels_per_page,
            budget,
        )?;
        out.outside_line_count = Some(grouped.outside_count);
        if grouped.by_cell.iter().all(Vec::is_empty) {
            return Err("no_owned_lines");
        }
        let grouped = grouped.by_cell;
        let mut remaining = limits.output_bytes;
        let mut local = vec![None; grouped.len()];
        for (cell, boxes) in grouped.into_iter().enumerate() {
            if boxes.is_empty() {
                continue;
            }
            let mut lines = Vec::with_capacity(boxes.len());
            for b in boxes {
                if budget.expired() {
                    return Err("deadline");
                }
                let text = recognizer
                    .recognize(
                        LineRaster {
                            page: view(&raster),
                            rect: b,
                        },
                        remaining,
                        budget,
                    )
                    .map_err(|_| "recognizer_failed")?;
                if budget.expired() {
                    return Err("deadline");
                }
                if text.trim().is_empty() || text.contains(['\r', '\n']) {
                    return Err("invalid_line_text");
                }
                remaining = remaining.checked_sub(text.len()).ok_or("output_limit")?;
                lines.push(ObservedCellLine { rect: b, text });
            }
            local[cell] = Some(lines);
        }
        Ok(local)
    })();
    match attempt {
        Ok(lines) => {
            out.lines = lines;
            out.status = TableReadoutStatus::ObservedLines;
        }
        Err(r) => {
            out.status = TableReadoutStatus::Refused(r);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::StageRefusal;
    use super::*;
    use crate::pdf::raster_table_topology::inspect;
    fn b(l: u32, t: u32, r: u32, d: u32) -> PixelBox {
        PixelBox {
            left: l,
            top: t,
            right: r,
            bottom: d,
        }
    }
    fn raster(p: &[u8]) -> Raster<'_> {
        Raster {
            width: 160,
            height: 160,
            channels: 1,
            pixels: p,
        }
    }
    fn budget() -> Budget<'static> {
        Budget {
            scope: "fixture",
            deadline: std::time::Instant::now() + std::time::Duration::from_secs(30),
        }
    }
    fn pixels() -> Vec<u8> {
        let mut p = vec![255; 160 * 160];
        for y in 16..=144 {
            for x in 16..=144 {
                if [16, 80, 144].contains(&y) || [16, 144].contains(&x) || (x == 80 && y >= 80) {
                    p[y * 160 + x] = 0
                }
            }
        }
        p
    }
    struct Det {
        boxes: Vec<PixelBox>,
        calls: usize,
    }
    impl Detector for Det {
        fn identity(&self) -> &str {
            "synthetic detector"
        }
        fn detect(
            &mut self,
            _: Raster<'_>,
            _: usize,
            _: Budget<'_>,
        ) -> Result<Vec<PixelBox>, StageRefusal> {
            self.calls += 1;
            Ok(self.boxes.clone())
        }
    }
    struct Rec<'a> {
        pixels: &'a [u8],
        calls: usize,
        fail: Option<usize>,
    }
    impl Recognizer for Rec<'_> {
        fn identity(&self) -> &str {
            "synthetic recognizer"
        }
        fn recognize(
            &mut self,
            line: LineRaster<'_>,
            _: usize,
            _: Budget<'_>,
        ) -> Result<String, StageRefusal> {
            self.calls += 1;
            let r = line.rect();
            assert_eq!(line.channels(), 1);
            for (i, row) in line.rows().enumerate() {
                let off = (r.top as usize + i) * 160 + r.left as usize;
                assert_eq!(row, &self.pixels[off..off + row.len()]);
                assert_eq!(row.as_ptr(), self.pixels[off..].as_ptr());
            }
            if self.fail == Some(self.calls) {
                return Err(StageRefusal);
            }
            Ok(format!("line {}", self.calls))
        }
    }
    fn run(
        p: &[u8],
        boxes: Vec<PixelBox>,
        fail: Option<usize>,
        limits: Limits,
    ) -> (TableCellReadout, usize, usize) {
        let g = inspect(raster(p), b(0, 0, 160, 160), budget()).unwrap();
        let mut d = Det { boxes, calls: 0 };
        let mut r = Rec {
            pixels: p,
            calls: 0,
            fail,
        };
        let o = read_table_candidate(raster(p), g, &mut d, &mut r, limits, budget());
        (o, d.calls, r.calls)
    }
    #[test]
    fn merged_observations_are_borrowed_and_missing_is_unknown() {
        let p = pixels();
        let boxes = vec![b(25, 25, 60, 31), b(25, 40, 60, 46), b(25, 100, 60, 106)];
        let (o, d, r) = run(&p, boxes.clone(), None, Limits::default());
        assert_eq!((d, r), (1, 3));
        assert_eq!(o.status(), &TableReadoutStatus::ObservedLines);
        assert_eq!(o.geometry().spans().len(), 3);
        assert_eq!(o.observed_lines()[0].as_ref().unwrap()[1].rect, boxes[1]);
        assert_eq!(o.observed_lines()[1].as_ref().unwrap()[0].text, "line 3");
        assert_eq!(o.observed_lines()[2], None);
        use wirefold::codec::syntax::{cerealize_term, decerealize_term, SyntaxTerm as T};
        let t = o.receipt_term();
        assert_eq!(decerealize_term(&cerealize_term(&t)).unwrap(), t);
        let T::Bu(f) = t else { panic!() };
        assert_eq!(
            f.iter()
                .find(|x| x.0 == "table_content_complete")
                .unwrap()
                .1,
            T::Unknown
        );
    }
    #[test]
    fn ownership_and_order_fail_before_recognition() {
        let p = pixels();
        for boxes in [
            vec![b(70, 100, 90, 110)],
            vec![b(16, 25, 60, 31)],
            vec![b(25, 25, 60, 31), b(25, 25, 60, 31)],
            vec![b(30, 30, 30, 31)],
            vec![],
            vec![b(1, 1, 5, 5)],
        ] {
            let (o, d, r) = run(&p, boxes, None, Limits::default());
            assert!(matches!(o.status(), TableReadoutStatus::Refused(_)));
            assert_eq!((d, r), (1, 0));
            assert!(o.observed_lines().iter().all(Option::is_none));
        }
    }
    #[test]
    fn mixed_page_lines_are_only_ignored_when_disjoint_from_actual_outer_rules() {
        let p = pixels();
        let boxes = vec![
            b(1, 1, 12, 12),
            b(25, 40, 60, 46),
            b(25, 25, 60, 31),
            b(1, 148, 100, 154),
        ];
        let (o, d, r) = run(
            &p,
            boxes,
            None,
            Limits {
                crop_pixels_per_page: 420,
                ..Limits::default()
            },
        );
        assert_eq!((d, r), (1, 2));
        assert_eq!(o.status(), &TableReadoutStatus::ObservedLines);
        assert_eq!(o.outside_line_count(), Some(2));
        assert_eq!(
            o.observed_lines()[0]
                .as_ref()
                .unwrap()
                .iter()
                .map(|l| l.rect)
                .collect::<Vec<_>>(),
            [b(25, 25, 60, 31), b(25, 40, 60, 46)]
        );
        let (o, _, r) = run(&p, vec![b(1, 1, 12, 12)], None, Limits::default());
        assert_eq!(r, 0);
        assert_eq!(o.status(), &TableReadoutStatus::Refused("no_owned_lines"));
        assert_eq!(o.outside_line_count(), Some(1));
        assert!(o.observed_lines().iter().all(Option::is_none));
        let (o, _, r) = run(
            &p,
            vec![b(1, 1, 12, 12), b(1, 12, 30, 17)],
            None,
            Limits::default(),
        );
        assert_eq!(r, 0);
        assert_eq!(
            o.status(),
            &TableReadoutStatus::Refused("unowned_or_crossing_line")
        );
        assert_eq!(o.outside_line_count(), None);
    }
    #[test]
    fn stage_failure_and_budget_are_atomic() {
        let p = pixels();
        let boxes = vec![b(25, 25, 60, 31), b(25, 40, 60, 46)];
        let (o, _, r) = run(&p, boxes.clone(), Some(2), Limits::default());
        assert_eq!(r, 2);
        assert_eq!(
            o.status(),
            &TableReadoutStatus::Refused("recognizer_failed")
        );
        assert!(o.observed_lines().iter().all(Option::is_none));
        let (o, _, r) = run(
            &p,
            boxes.clone(),
            None,
            Limits {
                crop_pixels_per_page: 1,
                ..Limits::default()
            },
        );
        assert_eq!(r, 0);
        assert_eq!(o.status(), &TableReadoutStatus::Refused("crop_limit"));
        let (o, _, r) = run(
            &p,
            boxes,
            None,
            Limits {
                output_bytes: 7,
                ..Limits::default()
            },
        );
        assert_eq!(r, 2);
        assert_eq!(o.status(), &TableReadoutStatus::Refused("output_limit"));
        assert!(o.observed_lines().iter().all(Option::is_none));
    }
    #[test]
    fn raster_identity_is_checked_before_any_stage() {
        let mut p = pixels();
        let g = inspect(raster(&p), b(0, 0, 160, 160), budget()).unwrap();
        p[0] = 1;
        let mut d = Det {
            boxes: vec![b(25, 25, 60, 31)],
            calls: 0,
        };
        let mut r = Rec {
            pixels: &p,
            calls: 0,
            fail: None,
        };
        let o = read_table_candidate(raster(&p), g, &mut d, &mut r, Limits::default(), budget());
        assert_eq!(o.status(), &TableReadoutStatus::Refused("raster_identity"));
        assert_eq!((d.calls, r.calls), (0, 0));
    }
}
