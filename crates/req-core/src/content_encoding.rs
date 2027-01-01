//! How the body of an answer is packed (`Content-Encoding`), and its unpacking. Done here and not by
//! the HTTP client, which would hide the size on the wire.

use brotli_decompressor::{BrotliDecoderParameter, Decompressor};
use flate2::bufread::MultiGzDecoder;
use reqwest::header::{CONTENT_ENCODING, HeaderMap};
use std::io::{BufRead, Read};

/// What requests ask for: exactly the kinds of [`ContentEncoding`].
pub(crate) const ACCEPTED: &str = "gzip, br";
const INPUT_BUFFER: usize = 8 * 1024;

#[derive(Clone, Copy)]
pub(crate) enum ContentEncoding {
    Gzip,
    Brotli,
}

impl ContentEncoding {
    /// `None`: not packed, or in a way the app cannot unpack.
    pub fn of(headers: &HeaderMap) -> Option<Self> {
        match headers.get(CONTENT_ENCODING)?.to_str().ok()?.trim().to_ascii_lowercase().as_str() {
            "gzip" => Some(Self::Gzip),
            "br" => Some(Self::Brotli),
            _ => None,
        }
    }

    /// Unpacks as it is read, so the reader decides how much it takes.
    pub fn unpack<'a>(self, body: impl BufRead + 'a) -> Box<dyn Read + 'a> {
        match self {
            Self::Gzip => Box::new(MultiGzDecoder::new(body)),
            Self::Brotli => {
                let mut decoder = Decompressor::new(body, INPUT_BUFFER);
                // HTTP allows windows up to 16 MB; the larger ones of this decoder could take 1 GB of memory.
                decoder.set_parameter(BrotliDecoderParameter::BROTLI_DECODER_PARAM_LARGE_WINDOW, 0);
                Box::new(decoder)
            }
        }
    }
}
