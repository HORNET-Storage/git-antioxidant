use std::io;
use std::io::{Read as _, Write as _};

use gix_zlib::stream::deflate;
use gix_zlib::{Decompress, stream::inflate};

#[test]
fn errors_keep_the_underlying_cause() {
    let mut checksum_mismatch = deflated(b"the trailing checksum protects this data");
    *checksum_mismatch.last_mut().expect("the stream is never empty") ^= 0xff;
    let err = inflate::read(&mut checksum_mismatch.as_slice(), &mut Decompress::new(), &mut [0; 128])
        .expect_err("an invalid checksum must fail");
    assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    insta::assert_debug_snapshot!(err, "errors keep the underlying cause", @"
    Custom {
        kind: InvalidInput,
        error: corrupt deflate stream: incorrect data check
        
        Caused by:
            0: Invalid input data,
    }
    ");

    let mut corrupt_header = deflated(b"the header check protects this data");
    corrupt_header[0] = 0xff;
    let err = inflate::read(&mut corrupt_header.as_slice(), &mut Decompress::new(), &mut [0; 128])
        .expect_err("a corrupt stream must fail");
    insta::assert_debug_snapshot!(err, "errors keep the underlying cause", @"
    Custom {
        kind: InvalidInput,
        error: corrupt deflate stream: incorrect header check
        
        Caused by:
            0: Invalid input data,
    }
    ");
}

#[test]
fn measure_reports_sizes_and_leaves_what_follows_unread() -> io::Result<()> {
    let mut input = deflated(b"first stream, which is a bit longer");
    let first_len = input.len();
    input.extend(deflated(b"second"));
    input.extend_from_slice(b"trailer");

    let mut measure = inflate::Measure::default();
    let mut rd = input.as_slice();
    assert_eq!(measure.read(&mut rd)?, (35, first_len as u64));
    assert_eq!(measure.read(&mut rd)?, (6, (input.len() - first_len - 7) as u64));
    assert_eq!(rd, b"trailer");
    Ok(())
}

#[test]
fn measure_handles_every_truncation_boundary() -> gix_error::TestResult {
    let data = b"truncation can interrupt the header, body, or checksum";
    let input = crate::stream::deflate::compressed(data, gix_zlib::Compression::NONE);
    // A single stored block makes partial output sizes predictable: two zlib header bytes,
    // five stored-block header bytes, the literal body, and four Adler-32 bytes.
    assert_eq!(
        input.len(),
        data.len() + 11,
        "the fixture contains exactly one stored block"
    );
    assert_eq!(
        &input[7..input.len() - 4],
        data,
        "the stored block contains the literal body"
    );

    for capacity in [1, input.len()] {
        let mut measure = inflate::Measure::default();
        for end in 0..=input.len() {
            let mut rd = io::BufReader::with_capacity(capacity, &input[..end]);
            let result = measure.read(&mut rd);
            #[cfg(feature = "sirocco")]
            if end < input.len() {
                let err = result.expect_err("every incomplete stream must be rejected by the scanner");
                assert_eq!(
                    err.kind(),
                    io::ErrorKind::UnexpectedEof,
                    "truncation at byte {end} with reader capacity {capacity} must report UnexpectedEof"
                );
                continue;
            }
            assert_eq!(
                result?,
                (end.saturating_sub(7).min(data.len()) as u64, end as u64),
                "measurement reports decoded body bytes and consumed input at byte {end}, reader capacity {capacity}"
            );
        }
    }
    Ok(())
}

#[test]
fn measure_rejects_corrupt_streams() {
    let mut corrupt_header = deflated(b"the header check protects this data");
    corrupt_header[0] = 0xff;
    let err = inflate::Measure::default()
        .read(&mut corrupt_header.as_slice())
        .expect_err("a corrupt stream must fail");
    assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
}

#[test]
fn content_is_read_a_piece_at_a_time_up_to_the_end_of_its_stream() -> io::Result<()> {
    let data: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8 ^ (n / 1000) as u8).collect();
    let streams = [
        ("deflated", deflated(&data)),
        ("stored", crate::stream::stored::stored(&data, 4096)),
    ];
    for (name, stream) in streams {
        let mut input = stream.clone();
        input.extend_from_slice(b"what follows");
        let mut content =
            inflate::Content::new(io::BufReader::with_capacity(1000, input.as_slice()), data.len() as u64);
        let mut out = Vec::new();
        let mut piece = [0; 777];
        loop {
            let read = content.read(&mut piece)?;
            if read == 0 {
                break;
            }
            out.extend_from_slice(&piece[..read]);
        }
        assert!(out == data, "{name}: the content is read whole");
        assert_eq!(content.left(), 0, "{name}: nothing of the content is left");
        let mut rest = Vec::new();
        content.into_inner().read_to_end(&mut rest)?;
        assert_eq!(rest, b"what follows", "{name}: what follows the stream is left unread");
    }
    Ok(())
}

#[test]
fn every_fault_of_a_stream_is_an_error_and_never_a_short_read() {
    let read = |stream: &[u8], len: usize| -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        inflate::Content::new(stream, len as u64).read_to_end(&mut out)?;
        Ok(out)
    };
    let small = b"a stream that is cut off at every byte, and never read short".to_vec();
    for (name, stream) in [
        ("deflated", deflated(&small)),
        ("stored", crate::stream::stored::stored(&small, 7)),
    ] {
        assert_eq!(read(&stream, small.len()).expect("a stream that's whole"), small);
        for end in 0..stream.len() {
            let err = read(&stream[..end], small.len()).expect_err("input that ends before its stream");
            assert_eq!(
                err.kind(),
                io::ErrorKind::UnexpectedEof,
                "{name}: input cut after {end} bytes ends early, and says so: {err}"
            );
        }
        let err = read(&stream, small.len() + 1).expect_err("a stream shorter than its length");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{name}");
        assert_eq!(
            err.to_string(),
            format!(
                "The zlib stream ends after {} of the {} bytes of its content",
                small.len(),
                small.len() + 1
            )
        );
        let err = read(&stream, small.len() - 1).expect_err("a stream longer than its length");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{name}");
        assert_eq!(
            err.to_string(),
            format!(
                "The zlib stream holds more than the {} bytes of its content",
                small.len() - 1
            )
        );
        let mut exactly = vec![0; small.len() - 1];
        let err = inflate::Content::new(stream.as_slice(), exactly.len() as u64)
            .read_exact(&mut exactly)
            .expect_err("the read that gives the last byte checks the stream's end");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{name}");
    }

    let large = crate::stream::stored::noise(3 * 65_535);
    let mut changed = crate::stream::stored::stored(&large, 65_535);
    let middle = changed.len() / 2;
    changed[middle] ^= 0x01;
    let err = read(&changed, large.len()).expect_err("a byte changed in the middle of the content");
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    assert!(
        format!("{err:?}").contains("incorrect data check"),
        "the checksum finds the changed byte: {err:?}"
    );

    let mut corrupt = deflated(&large);
    let middle = corrupt.len() / 2;
    for byte in &mut corrupt[middle..middle + 16] {
        *byte = !*byte;
    }
    let err = read(&corrupt, large.len()).expect_err("bytes changed in the middle of a deflated stream");
    assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{err:?}");

    assert_eq!(
        read(&crate::stream::stored::stored(&[], 1), 0).expect("an empty stream"),
        Vec::<u8>::new()
    );
    let err = read(&crate::stream::stored::stored(b"x", 1), 0).expect_err("a byte where none is expected");
    assert_eq!(
        err.to_string(),
        "The zlib stream holds more than the 0 bytes of its content"
    );
}

fn deflated(data: &[u8]) -> Vec<u8> {
    let mut out = deflate::Write::new(Vec::new(), gix_zlib::Compression::BEST_SPEED);
    out.write_all(data).expect("in-memory writes never fail");
    out.flush().expect("in-memory flushes never fail");
    out.into_inner()
}
