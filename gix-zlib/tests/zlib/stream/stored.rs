use std::io::Write as _;

use gix_zlib::stream::stored;

/// `len` bytes from a generator, which no compressor shortens.
pub(crate) fn noise(len: usize) -> Vec<u8> {
    let mut state: u32 = 0x2545_f491;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 11) as u8
        })
        .collect()
}

/// `content` as a stored stream, written `piece` bytes at a time.
pub(crate) fn stored(content: &[u8], piece: usize) -> Vec<u8> {
    let mut out = stored::Write::new(Vec::new(), content.len() as u64);
    for chunk in content.chunks(piece.max(1)) {
        out.write_all(chunk).expect("the content fits the stream");
    }
    out.finish().expect("all of the content was written")
}

/// The content of the zlib stream `stream`, as zlib-rs reads it.
fn inflated(stream: &[u8], len: usize) -> Vec<u8> {
    let mut out = vec![0; len + 1];
    let mut state = gix_zlib::Decompress::new();
    let status = state
        .decompress(stream, &mut out, gix_zlib::FlushDecompress::Finish)
        .expect("zlib reads the stream");
    assert_eq!(status, gix_zlib::Status::StreamEnd, "the stream ends");
    assert_eq!(state.total_in(), stream.len() as u64, "zlib reads all of the stream");
    out.truncate(state.total_out() as usize);
    out
}

#[test]
fn a_stored_stream_takes_the_length_that_its_content_gives_and_zlib_reads_its_content() {
    let block = stored::BLOCK;
    for len in [0, 1, 100, block - 1, block, block + 1, 2 * block, 3 * block + 17] {
        let content = noise(len);
        for piece in [1, 1000, block, len.max(1)] {
            if piece == 1 && len > 5000 {
                continue;
            }
            let stream = stored(&content, piece);
            assert_eq!(
                Some(stream.len() as u64),
                stored::len(len as u64),
                "{len} bytes of content written {piece} at a time take the length that it gives"
            );
            assert_eq!(&stream[..2], &[0x78, 0x01], "a zlib header of a stream of level 0");
            assert_eq!(
                inflated(&stream, len),
                content,
                "zlib reads the content of {len} bytes written {piece} at a time"
            );
        }
    }
}

#[test]
fn the_length_of_a_stored_stream_is_known_from_its_contents_alone() {
    assert_eq!(stored::len(0), Some(11), "the header, one empty block and the checksum");
    assert_eq!(stored::len(65_535), Some(65_535 + 11), "one full block");
    assert_eq!(stored::len(65_536), Some(65_536 + 16), "a full block and one of a byte");
    assert_eq!(stored::len(u64::MAX), None, "a length that doesn't fit into 64 bits");
}

#[test]
fn content_beyond_or_short_of_the_length_is_refused() {
    let mut out = stored::Write::new(Vec::new(), 3);
    let err = out
        .write_all(b"four")
        .expect_err("more content than the stream has room for");
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(
        err.to_string(),
        "4 bytes of content were given to a stored zlib stream that has room for 3 more"
    );

    let mut out = stored::Write::new(Vec::new(), 3);
    out.write_all(b"tw").expect("two bytes fit");
    let err = out.finish().expect_err("content that ends early");
    assert_eq!(err.kind(), std::io::ErrorKind::UnexpectedEof);
    assert_eq!(
        err.to_string(),
        "The content of a stored zlib stream ended 1 bytes before the length that the stream was made for"
    );
}
