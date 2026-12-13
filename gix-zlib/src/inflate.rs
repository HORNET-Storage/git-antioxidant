use gix_error::Result;
use gix_error::{ResultExt, message};

#[cfg(not(feature = "sirocco"))]
use crate::FlushDecompress;
use crate::{Inflate, Status};

#[cfg(feature = "sirocco")]
impl Default for Inflate {
    fn default() -> Self {
        Self {
            state: Box::new(sirocco::inflate::Decoder::new(sirocco::Format::Zlib)),
            sirocco_done: false,
        }
    }
}

impl Inflate {
    /// Decompress the zlib stream at the start of `input` into `out`, returning `(status, consumed_in, written_out)`.
    ///
    /// If `out` can hold the whole decompressed stream, the status is [`Status::StreamEnd`]. Otherwise this behaves
    /// like [`Self::prefix()`].
    /// Cannot be run multiple times without [resetting](Self::reset()) in between.
    pub fn once(&mut self, input: &[u8], out: &mut [u8]) -> Result<(Status, usize, usize)> {
        self.prefix(input, out)
    }

    /// Decompress as much of the zlib stream at the start of `input` as fits into `out` in a single step,
    /// returning `(status, consumed_in, written_out)`.
    ///
    /// Requires a fresh instance or a call to [`Self::reset()`] before starting another stream.
    /// The decompression can be continued with [`Self::rest()`].
    pub fn prefix(&mut self, input: &[u8], out: &mut [u8]) -> Result<(Status, usize, usize)> {
        #[cfg(feature = "sirocco")]
        {
            let p = self
                .state
                .decompress(input, out, true)
                .map_err(sirocco_error)
                .or_raise(|| message("Could not decode zip stream"))?;
            self.sirocco_done = p.done;
            let status = if p.done { Status::StreamEnd } else { Status::Ok };
            Ok((status, p.consumed, p.output.len()))
        }
        #[cfg(not(feature = "sirocco"))]
        {
            let before_in = self.state.total_in();
            let before_out = self.state.total_out();
            let status = self
                .state
                .decompress(input, out, FlushDecompress::None)
                .or_raise(|| message("Could not decode zip stream"))?;
            Ok((
                status,
                (self.state.total_in() - before_in) as usize,
                (self.state.total_out() - before_out) as usize,
            ))
        }
    }

    /// Decompress the rest of the stream that [`Self::prefix()`] started, from `input` (what follows the input it
    /// consumed) until the stream ends or `len` bytes are written.
    ///
    /// `prefix` is what `prefix()` wrote. `out` receives the output after its first `skip` bytes, which includes
    /// `prefix[skip..]`, and is cleared first. Returns how many bytes were written to `out`.
    /// `skip` must not exceed `prefix.len()`, and `len` must fit at least `prefix[skip..]`.
    /// To decode the entire stream, `len` must fit all decompressed bytes after `skip`, including that prefix tail.
    /// If `prefix()` already finished the stream, only the prefix tail is returned and `input` is left unused.
    pub fn rest(&mut self, input: &[u8], prefix: &[u8], skip: usize, out: &mut Vec<u8>, len: usize) -> Result<usize> {
        out.clear();
        #[cfg(feature = "sirocco")]
        {
            if self.sirocco_done {
                out.extend_from_slice(&prefix[skip..]);
                return Ok(out.len());
            }
            // The decoder needs the output so far in front of where it writes.
            out.resize(skip + len, 0);
            out[..prefix.len()].copy_from_slice(prefix);
            let p = self
                .state
                .decompress(input, out, true)
                .map_err(sirocco_error)
                .or_raise(|| message("Could not decode zip stream"))?;
            self.sirocco_done = p.done;
            let n = prefix.len() + p.output.len() - skip;
            out.drain(..skip);
            out.truncate(n);
            Ok(n)
        }
        #[cfg(not(feature = "sirocco"))]
        {
            out.resize(len, 0);
            let held = prefix.len() - skip;
            out[..held].copy_from_slice(&prefix[skip..]);
            let mut input = input;
            let n = crate::stream::inflate::read(&mut input, &mut self.state, &mut out[held..])
                .or_raise(|| message("Could not decode zip stream"))?;
            out.truncate(held + n);
            Ok(held + n)
        }
    }

    /// Like [`Self::rest()`], but drives the stream to [`Status::StreamEnd`] (verifying its Adler-32 checksum) and
    /// detects decompressed bytes past `len`.
    ///
    /// `skip` must not exceed `prefix.len()`, and `len` must fit at least `prefix[skip..]`.
    /// Returns `(status, written)` where `written` is strictly greater than `len` if the stream produces extra output
    /// beyond `len`.
    pub fn rest_complete(
        &mut self,
        input: &[u8],
        prefix: &[u8],
        skip: usize,
        out: &mut Vec<u8>,
        len: usize,
    ) -> Result<(Status, usize)> {
        out.clear();
        #[cfg(feature = "sirocco")]
        {
            if self.sirocco_done {
                let tail = &prefix[skip..];
                out.try_reserve_exact(tail.len())
                    .map_err(|_| message("Cannot allocate decompression buffer").allocation_failure())?;
                out.extend_from_slice(tail);
                return Ok((Status::StreamEnd, out.len()));
            }
            let Some(alloc_len) = skip.checked_add(len).and_then(|v| v.checked_add(1)) else {
                return Err(message("Cannot allocate decompression buffer: size overflow")
                    .allocation_failure()
                    .into());
            };
            out.try_reserve_exact(alloc_len)
                .map_err(|_| message("Cannot allocate decompression buffer").allocation_failure())?;
            out.resize(alloc_len, 0);
            out[..prefix.len()].copy_from_slice(prefix);
            let p = self
                .state
                .decompress(input, out, true)
                .map_err(sirocco_error)
                .or_raise(|| message("Could not decode zip stream"))?;
            self.sirocco_done = p.done;
            let n = prefix.len() + p.output.len() - skip;
            let status = if p.done { Status::StreamEnd } else { Status::Ok };
            out.drain(..skip);
            out.truncate(n.min(len));
            Ok((status, n))
        }
        #[cfg(not(feature = "sirocco"))]
        {
            out.try_reserve_exact(len)
                .map_err(|_| message("Cannot allocate decompression buffer").allocation_failure())?;
            out.resize(len, 0);
            let held = prefix.len() - skip;
            out[..held].copy_from_slice(&prefix[skip..]);
            let mut rest_input = input;
            let mut dst = &mut out[held..];
            let mut written_total = 0;
            let mut stream_end = false;
            while !dst.is_empty() {
                let before_in = self.state.total_in();
                let before_out = self.state.total_out();
                let flush = if rest_input.is_empty() {
                    FlushDecompress::Finish
                } else {
                    FlushDecompress::None
                };
                let status = self
                    .state
                    .decompress(rest_input, dst, flush)
                    .or_raise(|| message("Could not decode zip stream"))?;
                let consumed = (self.state.total_in() - before_in) as usize;
                let written = (self.state.total_out() - before_out) as usize;
                rest_input = &rest_input[consumed..];
                dst = &mut dst[written..];
                written_total += written;
                if status == Status::StreamEnd {
                    stream_end = true;
                    break;
                }
                if consumed == 0 && written == 0 {
                    break;
                }
            }
            let total = held + written_total;
            out.truncate(total);
            if stream_end {
                return Ok((Status::StreamEnd, total));
            }
            if total < len {
                return Ok((Status::Ok, total));
            }
            let mut beyond = [0u8; 1];
            loop {
                let before_in = self.state.total_in();
                let before_out = self.state.total_out();
                let flush = if rest_input.is_empty() {
                    FlushDecompress::Finish
                } else {
                    FlushDecompress::None
                };
                let status = self
                    .state
                    .decompress(rest_input, &mut beyond, flush)
                    .or_raise(|| message("Could not decode zip stream"))?;
                let consumed = (self.state.total_in() - before_in) as usize;
                let written = (self.state.total_out() - before_out) as usize;
                rest_input = &rest_input[consumed..];
                if written > 0 {
                    return Ok((status, total.saturating_add(written)));
                }
                if status == Status::StreamEnd {
                    return Ok((Status::StreamEnd, total));
                }
                if consumed == 0 {
                    return Ok((status, total));
                }
            }
        }
    }

    /// Ready this instance for decoding another data stream.
    pub fn reset(&mut self) {
        self.state.reset();
        #[cfg(feature = "sirocco")]
        {
            self.sirocco_done = false;
        }
    }
}

/// The error `zlib-rs` would report for a `sirocco` one.
#[cfg(feature = "sirocco")]
fn sirocco_error(err: sirocco::inflate::Error) -> gix_error::Error {
    match err {
        sirocco::inflate::Error::PresetDictionary => {
            message("Decompressing this input requires a dictionary").validation_error()
        }
        sirocco::inflate::Error::BadData | sirocco::inflate::Error::ChecksumMismatch => {
            message("Invalid input data").corrupted_error()
        }
        sirocco::inflate::Error::Truncated => message("Truncated input data").corrupted_error(),
        _ => message("stream error").into(),
    }
}
