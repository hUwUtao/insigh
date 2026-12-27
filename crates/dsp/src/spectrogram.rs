//! Spectrogram row representation packed as 16-bit normalized values for GPU ring texture upload.

/// Horizontal resolution of the spectrogram ring texture (matches GPU `R16Unorm` width).
pub const SPECTROGRAM_WIDTH: usize = 1024;

/// A single time slice of the spectrogram, packed as `u16` (`0` = dB floor, `65535` = dB ceiling).
#[derive(Clone, Copy)]
pub struct SpectrogramRow {
    /// Log-frequency mapped normalized energy values.
    pub data: [u16; SPECTROGRAM_WIDTH],
}

impl Default for SpectrogramRow {
    fn default() -> Self {
        Self {
            data: [0; SPECTROGRAM_WIDTH],
        }
    }
}
