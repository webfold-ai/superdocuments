//! Independent authored geometry controls. No benchmark data or OCR labels.
use std::time::{Duration, Instant};
use superdocuments::{
    ast::{Cell, Inline},
    pdf::{
        native_ocr::{Budget, PixelBox, Raster},
        raster_table_topology::{assemble_qualified_cells, inspect, Disposition, Refusal},
    },
};
use wirefold::codec::syntax::{cerealize_term, decerealize_term, SyntaxTerm};

fn budget() -> Budget<'static> {
    Budget {
        scope: "synthetic",
        deadline: Instant::now() + Duration::from_secs(30),
    }
}
fn scope() -> PixelBox {
    PixelBox {
        left: 0,
        top: 0,
        right: 160,
        bottom: 160,
    }
}
fn paint(mode: &str) -> Vec<u8> {
    let mut p = vec![255; 160 * 160];
    for y in [16, 80, 144] {
        if y == 16 && mode == "open" {
            continue;
        }
        let left = if y == 80 && matches!(mode, "rowspan" | "l-shape") {
            80
        } else {
            16
        };
        for x in left..=144 {
            p[y * 160 + x] = 0;
        }
    }
    for x in [16, 80, 144] {
        let top = if x == 80 && matches!(mode, "colspan" | "l-shape" | "partial") {
            80
        } else {
            16
        };
        for y in top..=144 {
            p[y * 160 + x] = 0;
        }
        if x == 80 && mode == "partial" {
            for y in 16..49 {
                p[y * 160 + x] = 0;
            }
        }
    }
    p
}
fn analyze(
    p: &[u8],
    r: PixelBox,
) -> Result<superdocuments::pdf::raster_table_topology::TableEvidence, Refusal> {
    inspect(
        Raster {
            width: 160,
            height: 160,
            channels: 1,
            pixels: p,
        },
        r,
        budget(),
    )
}
#[test]
fn raster_closed_and_merged_geometry() {
    let closed = analyze(&paint("closed"), scope()).unwrap();
    assert_eq!(closed.disposition(), Disposition::EnclosedCandidate);
    assert_eq!(closed.spans().len(), 4);
    let e = analyze(&paint("colspan"), scope()).unwrap();
    assert_eq!(e.disposition(), Disposition::EnclosedCandidate);
    assert_eq!(e.spans().len(), 3);
    assert_eq!(
        (
            e.spans()[0].row_start,
            e.spans()[0].row_end,
            e.spans()[0].col_start,
            e.spans()[0].col_end
        ),
        (0, 1, 0, 2)
    );
    let table = assemble_qualified_cells(
        &e,
        vec![Cell::text(vec![Inline::Text("authored".into())]); 3],
    )
    .unwrap();
    assert_eq!(table.rows[0][0].colspan, 2);
    assert!(table.head.is_empty());
    assert_eq!(
        table.rows[0][0].blocks,
        Cell::text(vec![Inline::Text("authored".into())]).blocks
    );
    let e = analyze(&paint("rowspan"), scope()).unwrap();
    assert_eq!((e.spans()[0].row_end, e.spans()[0].col_end), (2, 1));
    assert_eq!(e.spans().len(), 3);
}
#[test]
fn no_cells_when_partial_nonrectangular_or_open() {
    for (mode, want) in [
        ("partial", Disposition::AmbiguousEdge),
        ("l-shape", Disposition::NonRectangular),
    ] {
        let e = analyze(&paint(mode), scope()).unwrap();
        assert_eq!(e.disposition(), want);
        assert!(e.spans().is_empty());
        assert!(assemble_qualified_cells(&e, vec![]).is_none());
    }
    assert!(analyze(&paint("open"), scope()).map_or(true, |e| e.spans().is_empty()));
    let mut p = vec![255; 160 * 160];
    for y in [48, 96, 144] {
        for x in 16..=144 {
            p[y * 160 + x] = 0;
        }
    }
    for x in [16, 80, 144] {
        for y in 16..=144 {
            p[y * 160 + x] = 0;
        }
    }
    let e = analyze(&p, scope()).unwrap();
    assert_eq!(e.disposition(), Disposition::OpenOrDangling);
    assert!(e.spans().is_empty());
}
#[test]
fn wirefold_unknown_survives_binary_transport_and_nonzero_scope() {
    let p = paint("colspan");
    let full = analyze(&p, scope()).unwrap();
    let bounded = analyze(
        &p,
        PixelBox {
            left: 8,
            top: 8,
            right: 152,
            bottom: 152,
        },
    )
    .unwrap();
    assert_eq!(full.spans(), bounded.spans());
    assert_eq!(full.raster_sha256(), bounded.raster_sha256());
    for e in [full, analyze(&paint("partial"), scope()).unwrap()] {
        let term = e.receipt_term();
        let raw = cerealize_term(&term);
        assert_eq!(decerealize_term(&raw).unwrap(), term);
        let SyntaxTerm::Bu(fields) = term else {
            panic!()
        };
        assert_eq!(
            fields
                .iter()
                .find(|x| x.0 == "source_pdf_binding")
                .unwrap()
                .1,
            SyntaxTerm::Unknown
        );
        let cells = &fields.iter().find(|x| x.0 == "cell_spans").unwrap().1;
        if e.spans().is_empty() {
            assert_eq!(*cells, SyntaxTerm::Unknown);
        } else {
            let SyntaxTerm::Fourth(c) = cells else {
                panic!()
            };
            for cell in c {
                let SyntaxTerm::Bu(f) = cell else { panic!() };
                assert_eq!(
                    f.iter().find(|x| x.0 == "recognized_text").unwrap().1,
                    SyntaxTerm::Unknown
                );
            }
        }
    }
}
#[test]
fn source_bounds_and_cooperative_deadline_refuse() {
    assert_eq!(analyze(&[0; 8], scope()).unwrap_err(), Refusal::Bounds);
    let p = paint("closed");
    assert_eq!(
        inspect(
            Raster {
                width: 160,
                height: 160,
                channels: 1,
                pixels: &p
            },
            scope(),
            Budget {
                scope: "expired",
                deadline: Instant::now()
            }
        )
        .unwrap_err(),
        Refusal::Deadline
    );
}
