mod bands;
use ocr_pretrained_admission::{AdmittedModel, ModelKind, PinnedDictionary, PreparedModel};
use std::{fs, time::Instant};
use superdocuments::pdf::native_ocr::{
    self, Budget, Detector, Limits, LineRaster, PixelBox, Raster, Recognizer, StageRefusal, Status,
};
struct HorizontalBands<'a> {
    model: PreparedModel<'a>,
    id: String,
    single_band: bool,
}
impl Detector for HorizontalBands<'_> {
    fn identity(&self) -> &str {
        &self.id
    }
    fn detect(
        &mut self,
        r: Raster<'_>,
        max_lines: usize,
        budget: Budget<'_>,
    ) -> Result<Vec<PixelBox>, StageRefusal> {
        if budget.expired() || max_lines == 0 {
            return Err(StageRefusal);
        }
        let (w, h, c) = (r.width as usize, r.height as usize, r.channels as usize);
        let scale = (960. / w.max(h) as f64).min(1.);
        let dh = (((h as f64 * scale) / 32.).round() as usize * 32).max(32);
        let dw = (((w as f64 * scale) / 32.).round() as usize * 32).max(32);
        let mut input = vec![0.; 3 * dh * dw];
        let mean = [0.485, 0.456, 0.406];
        let std = [0.229, 0.224, 0.225];
        for y in 0..dh {
            if budget.expired() {
                return Err(StageRefusal);
            }
            let sy = ((y as f64 + 0.5) * h as f64 / dh as f64 - 0.5).clamp(0., h as f64 - 1.);
            let y0 = sy as usize;
            let y1 = (y0 + 1).min(h - 1);
            let fy = sy - y0 as f64;
            for x in 0..dw {
                let sx = ((x as f64 + 0.5) * w as f64 / dw as f64 - 0.5).clamp(0., w as f64 - 1.);
                let x0 = sx as usize;
                let x1 = (x0 + 1).min(w - 1);
                let fx = sx - x0 as f64;
                for ch in 0..3 {
                    let get = |y: usize, x: usize| {
                        r.pixels[(y * w + x) * c + if c == 1 { 0 } else { 2 - ch }] as f64
                    };
                    let v = (1. - fy) * ((1. - fx) * get(y0, x0) + fx * get(y0, x1))
                        + fy * ((1. - fx) * get(y1, x0) + fx * get(y1, x1));
                    input[(ch * dh + y) * dw + x] =
                        ((v.round() / 255. - mean[ch]) / std[ch]) as f32;
                }
            }
        }
        let t = Instant::now();
        let z = self.model.detector_map(input, dh, dw, true).map_err(|e| {
            eprintln!("{e}");
            StageRefusal
        })?;
        println!("detector_ms={}", t.elapsed().as_secs_f64() * 1000.);
        if budget.expired() {
            return Err(StageRefusal);
        }
        bands::boxes(
            &z,
            dw,
            dh,
            w,
            h,
            if self.single_band { 1 } else { max_lines },
            budget,
        )
    }
}
struct Rec<'a> {
    model: PreparedModel<'a>,
    dict: PinnedDictionary,
    id: String,
}
impl Recognizer for Rec<'_> {
    fn identity(&self) -> &str {
        &self.id
    }
    fn recognize(
        &mut self,
        l: LineRaster<'_>,
        max: usize,
        b: Budget<'_>,
    ) -> Result<String, StageRefusal> {
        if b.expired() {
            return Err(StageRefusal);
        }
        let w = (l.rect().right - l.rect().left) as usize;
        let h = (l.rect().bottom - l.rect().top) as usize;
        let t = Instant::now();
        let z = self
            .model
            .recognize_rows(l.rows(), w, h, l.channels(), &self.dict, max)
            .map_err(|e| {
                eprintln!("{e}");
                StageRefusal
            })?;
        println!("recognizer_ms={}", t.elapsed().as_secs_f64() * 1000.);
        if b.expired() {
            return Err(StageRefusal);
        }
        Ok(z)
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let program_start = Instant::now();
    let args = std::env::args().collect::<Vec<_>>();
    if args.len() != 7
        || !matches!(
            args[1].as_str(),
            "qualify-single-band" | "qualify-horizontal-bands"
        )
    {
        return Err("usage: sd-native-ocr-mount qualify-single-band|qualify-horizontal-bands PDF DETECTOR_ONNX RECOGNIZER_ONNX RECOGNIZER_DICTIONARY OUTPUT_DIRECTORY".into());
    }
    let output = std::path::Path::new(&args[6]);
    fs::create_dir_all(output)?;
    let model_start = Instant::now();
    let det = fs::read(&args[3])?;
    let rec = fs::read(&args[4])?;
    let dm = AdmittedModel::admit(&det, ModelKind::TinyDetector)?;
    let rm = AdmittedModel::admit_recognizer(&rec)?;
    let single_band = args[1] == "qualify-single-band";
    let dp = dm.prepare()?;
    let variant = if single_band {
        "axis-aligned-single-band-qualification-v1"
    } else {
        "axis-aligned-horizontal-bands-qualification-v1"
    };
    let mut d = HorizontalBands {
        id: format!("{}:{}", dp.identity(), variant),
        model: dp,
        single_band,
    };
    let pinned = PinnedDictionary::admit(&fs::read(&args[5])?, rm.kind())?;
    let rp = rm.prepare()?;
    let mut r = Rec {
        id: format!("{}:{}", rp.identity(), pinned.identity()),
        model: rp,
        dict: pinned,
    };
    println!(
        "model_load_admit_prepare_ms={}",
        model_start.elapsed().as_secs_f64() * 1000.
    );
    let pdf_start = Instant::now();
    let pdf = fs::read(&args[2])?;
    println!("pdf_read_ms={}", pdf_start.elapsed().as_secs_f64() * 1000.);
    let start = Instant::now();
    let out = native_ocr::extract_pdf_graph(
        &pdf,
        "local-qualified-fixture",
        Limits::default(),
        Some(&mut d),
        Some(&mut r),
    )?;
    println!(
        "status={:?} evidence={:?} in_memory_graph_extract_ms={}",
        out.pages,
        out.evidence,
        start.elapsed().as_secs_f64() * 1000.
    );
    println!("markdown {}", out.graph.to_markdown());
    if out.pages != [Status::Recognized] {
        return Err("fixture not recognized".into());
    }
    let output_start = Instant::now();
    let evidence = out.receipt_term().map_err(|e| e.msg)?;
    let raw = wirefold::codec::syntax::cerealize_term(&evidence);
    assert_eq!(
        wirefold::codec::syntax::decerealize_term(&raw).unwrap(),
        evidence
    );
    fs::write(output.join("graph.json"), out.graph.to_json())?;
    fs::write(output.join("receipt.wirefold"), raw)?;
    let docling = superdocuments::docling::export::from_graph(&out.graph);
    fs::write(
        output.join("docling.json"),
        serde_json::to_vec_pretty(&docling)?,
    )?;

    println!(
        "output_project_encode_write_ms={}",
        output_start.elapsed().as_secs_f64() * 1000.
    );
    println!(
        "main_elapsed_ms={}",
        program_start.elapsed().as_secs_f64() * 1000.
    );
    Ok(())
}
