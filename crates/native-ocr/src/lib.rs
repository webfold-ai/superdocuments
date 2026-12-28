include!("main.rs");
pub mod optical;
pub use runtime::{
    dictionary, recognition_input, AdmittedModel, ModelKind, PinnedDictionary, PreparedModel,
};

/// Experimental opt-in low-resolution grayscale line reconstruction.
/// Default recognition_input remains unchanged. Reconstruction is performed
/// once, then the original verified recognizer normalization is reused.
pub fn recognition_input_reconstructed_gray<'r>(
    rows: impl Iterator<Item = &'r [u8]>,
    w: usize,
    h: usize,
) -> Result<(usize, Vec<f32>), String> {
    let pixels = optical::reconstruct_gray_line_2x(rows, w, h)
        .map_err(|error| format!("optical reconstruction: {error:?}"))?;
    recognition_input(pixels.chunks_exact(w * 2), w * 2, h * 2, 1)
}
#[cfg(test)]
mod optical_integration_tests {
    use super::*;
    #[test]
    fn opt_in_preserves_original_normalization_and_default() {
        let pixels = [0, 15, 250, 255, 127, 64, 0, 255, 71, 17, 120, 241];
        let baseline = recognition_input(pixels.chunks_exact(4), 4, 3, 1).unwrap();
        let rebuilt = optical::reconstruct_gray_line_2x(pixels.chunks_exact(4), 4, 3).unwrap();
        let expected = recognition_input(rebuilt.chunks_exact(8), 8, 6, 1).unwrap();
        let actual = recognition_input_reconstructed_gray(pixels.chunks_exact(4), 4, 3).unwrap();
        assert_eq!(actual, expected);
        assert_eq!(
            baseline,
            recognition_input(pixels.chunks_exact(4), 4, 3, 1).unwrap()
        );
        assert!(
            recognition_input_reconstructed_gray(std::iter::once(pixels.as_slice()), 4, 3).is_err()
        );
    }
}
