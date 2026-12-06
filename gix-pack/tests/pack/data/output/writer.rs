//! [`Writer`] writes a pack one entry at a time: entries held in memory, a delta among them, and whole objects whose
//! content a reader gives a piece at a time, compressed as they're read or as they are, in stored blocks. The packs that
//! it writes are indexed by `git index-pack` and by `gix-pack`, which find in them exactly the objects that were written,
//! and their headers and trailers are those of Git's packs.
use std::{collections::BTreeSet, io::Read, io::Write, process::Stdio, sync::atomic::AtomicBool};

use gix_hash::ObjectId;
use gix_object::Kind;
use gix_pack::data::{
    Version,
    output::{
        self, Count,
        bytes::{Writer, stored_entry_len},
        entry::DeltaBase,
    },
};
use gix_testtools::{TestResult, tempfile::TempDir};
use gix_utils::progress;

/// `len` bytes from a generator that `seed` starts, which zlib can't compress.
fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

/// `len` bytes of lines that repeat, which zlib compresses well.
fn text(len: usize) -> Vec<u8> {
    b"a line of text that comes again and again\n"
        .iter()
        .copied()
        .cycle()
        .take(len)
        .collect()
}

/// A reader that gives its content at most `piece` bytes at a time, as a stream of a file does.
struct Pieces<'a> {
    content: &'a [u8],
    piece: usize,
}

impl Read for Pieces<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let len = buf.len().min(self.piece).min(self.content.len());
        buf[..len].copy_from_slice(&self.content[..len]);
        self.content = &self.content[len..];
        Ok(len)
    }
}

fn blob_id(object_hash: gix_hash::Kind, data: &[u8]) -> gix_hash::ObjectId {
    gix_object::compute_hash(object_hash, Kind::Blob, data).expect("a blob is hashed")
}

fn whole_entry(object_hash: gix_hash::Kind, data: &[u8]) -> gix_error::Result<output::Entry> {
    output::Entry::from_data(
        &Count::from_data(blob_id(object_hash, data), None),
        &gix_object::Data::new(data, Kind::Blob, object_hash),
        gix_zlib::Compression::DEFAULT,
    )
}

#[test]
fn a_pack_of_entries_in_memory_and_from_streams_is_read_by_git_and_by_gix_pack() -> TestResult {
    let object_hash = gix_testtools::object_hash();
    let small = b"a small file, held in memory".to_vec();
    let base = noise(1, 100_000);
    let mut changed = base.clone();
    changed[50_000..50_010].copy_from_slice(b"0123456789");
    let stored = noise(2, 3 * gix_zlib::stream::stored::BLOCK + 17);
    let compressed = text(200_000);
    let empty = Vec::new();
    let blobs = [&small, &base, &changed, &stored, &compressed, &empty];

    let mut writer = Writer::new(Vec::new(), blobs.len() as u32, Version::V2, object_hash)?;
    writer.write_entry(&whole_entry(object_hash, &small)?)?;
    writer.write_entry(&whole_entry(object_hash, &base)?)?;
    let delta = gix_pack::data::delta::encode(&base, &changed).ok_or("the changed file is a delta of its base")?;
    writer.write_entry(&output::Entry::from_delta(
        blob_id(object_hash, &changed),
        DeltaBase::Index(1),
        &delta,
        gix_zlib::Compression::DEFAULT,
    )?)?;
    let before = writer.written();
    let len = writer.write_stored_from_stream(
        Kind::Blob,
        stored.len() as u64,
        &mut Pieces {
            content: &stored,
            piece: 1000,
        },
    )?;
    assert_eq!(
        Some(len),
        stored_entry_len(stored.len() as u64),
        "an entry in stored blocks takes the length that its size gives"
    );
    assert_eq!(writer.written(), before + len, "the writer counts the entry's bytes");
    writer.write_from_stream(
        Kind::Blob,
        compressed.len() as u64,
        &mut Pieces {
            content: &compressed,
            piece: 7000,
        },
        gix_zlib::Compression::BEST_SPEED,
    )?;
    let len = writer.write_stored_from_stream(Kind::Blob, 0, &mut empty.as_slice())?;
    assert_eq!(Some(len), stored_entry_len(0), "an empty file takes one empty block");
    let written = writer.written();
    let (pack, trailer) = writer.finish()?;

    assert_eq!(
        pack.len() as u64,
        written + object_hash.len_in_bytes() as u64,
        "the trailer follows the entries"
    );
    assert_eq!(
        &pack[..12],
        &gix_pack::data::header::encode(Version::V2, blobs.len() as u32)[..],
        "the header names the pack's version and its number of entries"
    );
    let mut hasher = gix_hash::hasher(object_hash);
    hasher.update(&pack[..written as usize]);
    assert_eq!(
        hasher.try_finalize()?,
        trailer,
        "the trailer is the hash of every byte before it"
    );
    assert_eq!(
        &pack[written as usize..],
        trailer.as_slice(),
        "the pack ends with its trailer"
    );

    let expected: BTreeSet<ObjectId> = blobs.iter().map(|data| blob_id(object_hash, data)).collect();
    assert_eq!(expected.len(), blobs.len(), "every blob of the pack is another object");
    assert_eq!(
        indexed_by_git(&pack, object_hash)?,
        expected,
        "Git indexes the pack, and finds the objects that were written"
    );

    let dir = TempDir::new()?;
    let outcome = gix_pack::Bundle::write_to_directory(
        &mut pack.as_slice(),
        Some(dir.path()),
        &mut progress::Discard,
        &AtomicBool::new(false),
        None::<gix_object::find::Never>,
        object_hash,
        gix_pack::bundle::write::Options::default(),
    )?;
    let bundle = outcome.to_bundle().transpose()?.ok_or("a bundle is written")?;
    assert_eq!(
        bundle.index.num_objects() as usize,
        blobs.len(),
        "gix-pack indexes every entry"
    );
    let mut buf = Vec::new();
    for data in blobs {
        let object = bundle
            .find(
                &blob_id(object_hash, data),
                &mut buf,
                &mut gix_zlib::Inflate::default(),
                &mut gix_pack::cache::Never,
            )?
            .ok_or("gix-pack finds each object that was written")?
            .0;
        assert_eq!(object.kind, Kind::Blob);
        assert!(
            object.data == data.as_slice(),
            "gix-pack reads each object as it was written"
        );
    }
    Ok(())
}

#[test]
fn the_number_of_entries_that_a_pack_is_made_for_is_held_to() -> TestResult {
    let object_hash = gix_testtools::object_hash();
    let mut writer = Writer::new(Vec::new(), 1, Version::V2, object_hash)?;
    writer.write_stored_from_stream(Kind::Blob, 3, &mut b"one".as_slice())?;
    let err = writer
        .write_stored_from_stream(Kind::Blob, 3, &mut b"two".as_slice())
        .expect_err("a pack made for one entry takes no second");
    assert_eq!(
        err.to_string(),
        "The pack was made for 1 entries, and holds them all already"
    );

    let writer = Writer::new(Vec::new(), 2, Version::V2, object_hash)?;
    let err = writer.finish().expect_err("a pack made for two entries needs both");
    assert_eq!(err.to_string(), "The pack was made for 2 entries, and 0 were written");
    Ok(())
}

#[test]
fn content_that_ends_early_or_goes_on_is_refused_for_either_way_of_writing() -> TestResult {
    let object_hash = gix_testtools::object_hash();
    let content = text(100_000);
    let compression = gix_zlib::Compression::BEST_SPEED;
    for stored in [true, false] {
        let write = |size: u64| -> gix_error::Result<u64> {
            let mut writer = Writer::new(std::io::sink(), 1, Version::V2, object_hash)?;
            let mut input = Pieces {
                content: &content,
                piece: 4096,
            };
            if stored {
                writer.write_stored_from_stream(Kind::Blob, size, &mut input)
            } else {
                writer.write_from_stream(Kind::Blob, size, &mut input, compression)
            }
        };
        let err = write(content.len() as u64 + 1).expect_err("content shorter than its size is refused");
        assert_eq!(
            err.to_string(),
            "The content ended after 100000 of its 100001 bytes",
            "stored: {stored}"
        );
        let err = write(content.len() as u64 - 1).expect_err("content longer than its size is refused");
        assert_eq!(
            err.to_string(),
            "The content holds more than its 99999 bytes",
            "stored: {stored}"
        );
        write(content.len() as u64)?;
    }
    Ok(())
}

#[test]
fn an_error_of_the_stream_is_the_error_of_the_write() -> TestResult {
    struct Failing;
    impl Read for Failing {
        fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "a fault of the stored bytes",
            ))
        }
    }
    let mut writer = Writer::new(Vec::new(), 1, Version::V2, gix_testtools::object_hash())?;
    let err = writer
        .write_stored_from_stream(Kind::Blob, 10, &mut Failing)
        .expect_err("the stream's error stops the write");
    let shown = format!("{err:?}");
    assert!(
        shown.contains("a fault of the stored bytes"),
        "the stream's own error is kept: {shown}"
    );
    Ok(())
}

/// The objects that `git verify-pack -v` lists in `pack` once `git index-pack` indexed it, in a repository of
/// `object_hash` of their own.
fn indexed_by_git(pack: &[u8], object_hash: gix_hash::Kind) -> gix_testtools::Result<BTreeSet<ObjectId>> {
    let dir = TempDir::new()?;
    gix_testtools::git(dir.path(), &format!("init -q --object-format={object_hash} repo"))?;
    let repo = dir.path().join("repo");
    let written = dir.path().join("written.pack");
    let mut git = gix_testtools::git_command(&repo)
        .args(["index-pack", "--stdin"])
        .arg(&written)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    git.stdin.take().ok_or("git reads the pack")?.write_all(pack)?;
    let output = git.wait_with_output()?;
    if !output.status.success() {
        return Err(format!(
            "git index-pack refuses the pack: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    let output = gix_testtools::git_command(&repo)
        .args(["verify-pack", "-v"])
        .arg(written.with_extension("idx"))
        .output()?;
    if !output.status.success() {
        return Err(format!(
            "git verify-pack refuses the pack: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    let mut objects = BTreeSet::new();
    for line in String::from_utf8(output.stdout)?.lines() {
        let Some(hex) = line.split(' ').next() else {
            continue;
        };
        if let Ok(id) = ObjectId::from_hex(hex.as_bytes()) {
            objects.insert(id);
        }
    }
    Ok(objects)
}
