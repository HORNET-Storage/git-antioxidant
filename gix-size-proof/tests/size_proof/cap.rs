//! The caps are those that pillar 3 measured against, and random data stays within every cap, in the loose objects and
//! packs that Git writes at every compression level and in the zlib streams of `gix-zlib`, for both SHA-1 and SHA-256.

use std::{
    collections::HashMap,
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
};

use gix_hash::ObjectId;
use gix_object::Kind;
use gix_size_proof::{ProvenSize, cap};
use gix_testtools::TestResult;

use crate::{object_id_for, proven, proven_for, random_bytes};

#[test]
fn caps_are_those_that_pillar_3_measured_against() -> TestResult {
    assert_eq!(cap::PACK_HEADER_AND_TRAILER_SHA1, 32);
    assert_eq!(cap::PACK_HEADER_AND_TRAILER_SHA256, 44);
    assert_eq!(cap::PACK_HEADER_AND_TRAILER, 32);
    assert_eq!(cap::pack_header_and_trailer(gix_hash::Kind::Sha1), 32);
    assert_eq!(cap::pack_header_and_trailer(gix_hash::Kind::Sha256), 44);

    let one_mib_bytes = random_bytes(1 << 20, 1);
    let one_mib = proven(Kind::Blob, &one_mib_bytes)?;
    assert_eq!(
        cap::pack([one_mib]),
        Some(1_048_951),
        "the cap of a SHA-1 pack of one 1 MiB file"
    );
    assert_eq!(
        cap::pack_for(gix_hash::Kind::Sha1, [one_mib]),
        Some(1_048_951),
        "pack_for matches pack for SHA-1"
    );
    assert_eq!(
        cap::loose_object(one_mib),
        1_048_922,
        "the cap of a 1 MiB file as a loose object"
    );
    assert_eq!(
        cap::content(one_mib),
        1 << 20,
        "its content decompresses to its proven size"
    );

    let one_mib_sha256 = proven_for(gix_hash::Kind::Sha256, Kind::Blob, &one_mib_bytes)?;
    assert_eq!(
        cap::pack([one_mib_sha256]),
        Some(1_048_963),
        "the cap of a SHA-256 pack of one 1 MiB file adds 12 bytes for the 32-byte trailer"
    );
    assert_eq!(
        cap::pack_for(gix_hash::Kind::Sha256, [one_mib_sha256]),
        Some(1_048_963),
        "pack_for matches pack for SHA-256"
    );
    assert_eq!(
        cap::loose_object(one_mib_sha256),
        1_048_922,
        "loose object cap is identical for SHA-1 and SHA-256"
    );
    assert_eq!(
        cap::content(one_mib_sha256),
        1 << 20,
        "its content decompresses to its proven size"
    );

    let mut files = (2..5)
        .map(|seed| proven(Kind::Blob, &random_bytes(1 << 20, seed)))
        .collect::<TestResult<Vec<_>>>()?;
    files.push(proven(Kind::Blob, &random_bytes(100, 5))?);
    assert_eq!(
        cap::pack(files),
        Some(3_146_912),
        "the cap of a SHA-1 pack of three 1 MiB files and a 100-byte file"
    );

    let mut files_sha256 = (2..5)
        .map(|seed| proven_for(gix_hash::Kind::Sha256, Kind::Blob, &random_bytes(1 << 20, seed)))
        .collect::<TestResult<Vec<_>>>()?;
    files_sha256.push(proven_for(gix_hash::Kind::Sha256, Kind::Blob, &random_bytes(100, 5))?);
    assert_eq!(
        cap::pack(files_sha256),
        Some(3_146_924),
        "the cap of a SHA-256 pack of three 1 MiB files and a 100-byte file"
    );

    // Empty and mixed-kind pack caps.
    assert_eq!(cap::pack([]), Some(32), "empty pack defaults to SHA-1 header + trailer");
    assert_eq!(
        cap::pack_for(gix_hash::Kind::Sha1, []),
        Some(32),
        "empty SHA-1 pack is 32 bytes"
    );
    assert_eq!(
        cap::pack_for(gix_hash::Kind::Sha256, []),
        Some(44),
        "empty SHA-256 pack is 44 bytes"
    );
    let expected_mixed = 44 + cap::pack_entry(one_mib) + cap::pack_entry(one_mib_sha256);
    assert_eq!(
        cap::pack([one_mib, one_mib_sha256]),
        Some(expected_mixed),
        "mixed hash kinds use the max header/trailer (44 bytes)"
    );
    assert_eq!(
        cap::pack([one_mib_sha256, one_mib]),
        Some(expected_mixed),
        "mixed hash kinds use the max header/trailer regardless of order"
    );
    Ok(())
}

#[test]
fn deflate_bound_is_that_of_zlib_with_its_defaults() {
    assert_eq!(
        cap::deflate_bound(0),
        Some(13),
        "an empty stream takes 13 bytes at most"
    );
    assert_eq!(
        cap::deflate_bound(1 << 20),
        Some(1_048_909),
        "1 MiB grows by 320 bytes and the constant"
    );
    assert_eq!(
        cap::deflate_bound(u64::MAX),
        None,
        "a bound that doesn't fit into 64 bits isn't one"
    );
    assert_eq!(
        cap::in_transit(1 << 20),
        cap::deflate_bound(1 << 20),
        "a stream compressed on the connection is capped like any zlib stream"
    );
}

#[test]
fn the_lines_around_an_object_fit_into_the_overhead_of_a_stream() {
    assert_eq!(
        cap::OBJECT_STREAM_OVERHEAD,
        400,
        "pillar 3 / pillar 12 object stream overhead is 400 bytes"
    );
    // The longest lines that pillar 12 sends with an object: its size-proof line with the longest type, a size of 20
    // digits and a tail of 63 bytes, its header line, and the newline after its content, for both SHA-1 and SHA-256.
    let size = u64::MAX;
    for (label, hex_len, expected_proof_len, expected_header_len) in [
        ("SHA-1", 40_usize, 243_usize, 69_usize),
        ("SHA-256", 64_usize, 291_usize, 93_usize),
    ] {
        let hash = "0".repeat(hex_len);
        let proof_line = format!("proof {hash} commit {size} {hash} {}\n", "00".repeat(63));
        let header_line = format!("{hash} commit {size}\n");
        assert_eq!(
            proof_line.len(),
            expected_proof_len,
            "{label}: longest text proof line length"
        );
        assert_eq!(
            header_line.len(),
            expected_header_len,
            "{label}: longest header line length"
        );
        assert!(
            proof_line.len() <= 300,
            "{label}: a size-proof line takes at most 300 bytes, and this one takes {}",
            proof_line.len()
        );
        assert!(
            (proof_line.len() + header_line.len() + 1) as u64 <= cap::OBJECT_STREAM_OVERHEAD,
            "{label}: the lines and the newline ({}) fit into the overhead of a stream ({})",
            proof_line.len() + header_line.len() + 1,
            cap::OBJECT_STREAM_OVERHEAD
        );
    }
}

#[test]
fn entries_hold_waiting_objects_and_deltas_are_no_larger_than_them() -> TestResult {
    for hash_kind in [gix_hash::Kind::Sha1, gix_hash::Kind::Sha256] {
        let object = proven_for(hash_kind, Kind::Blob, &random_bytes(1000, 1))?;
        let mut waiting = cap::Waiting::default();
        waiting.insert(object);
        let expected = |data| cap::EntryCaps {
            data,
            in_pack: cap::pack_entry(object),
        };
        assert_eq!(
            waiting.whole(1000)?,
            expected(1000),
            "{hash_kind}: a whole object decompresses to its proven size"
        );
        assert_eq!(
            waiting.delta(400, 1000)?,
            expected(400),
            "{hash_kind}: a delta decompresses to its declared size, and its entry is capped like the object's"
        );
        assert!(waiting.whole(999).is_err(), "no object of 999 bytes is waiting");
        assert!(
            waiting.delta(400, 999).is_err(),
            "no object is waiting for a delta to make one of 999 bytes"
        );
        assert!(
            waiting.delta(1001, 1000).is_err(),
            "a delta is no larger than the object it makes"
        );

        assert!(waiting.remove(object), "the object arrived");
        assert!(waiting.is_empty(), "no other object is waiting");
        assert!(
            waiting.whole(1000).is_err(),
            "an object that arrived isn't waiting anymore"
        );
        assert!(!waiting.remove(object), "an object that arrived isn't waiting anymore");
    }
    Ok(())
}

/// Random blobs, of sizes around the boundaries of zlib's blocks and up to 3 MiB, four versions of a 200 KB file, and
/// two versions of a small 128-byte file that differ slightly, which Git stores as deltas.
fn blobs() -> Vec<Vec<u8>> {
    let mut blobs: Vec<_> = [0, 1, 100, 16_383, 16_384, 65_535, 65_536, 1 << 20, 3 << 20]
        .into_iter()
        .zip(1..)
        .map(|(len, seed)| random_bytes(len, seed))
        .collect();
    let file = random_bytes(200_000, 100);
    for version in 0..4_u8 {
        let mut changed = file.clone();
        changed[usize::from(version) * 1000..][..100].fill(version);
        blobs.push(changed);
    }
    let small_file = random_bytes(128, 200);
    for version in 0..2_u8 {
        let mut changed = small_file.clone();
        changed[usize::from(version) * 16] ^= 0xff;
        blobs.push(changed);
    }
    blobs
}

/// The name that Git is given for the blob at `index` of [`blobs()`] when packing it: the versions of each file share
/// their name, so that Git tries them as deltas of each other.
fn name(index: usize) -> String {
    if index < 9 {
        format!("blob-{index}")
    } else if index < 13 {
        "file".into()
    } else {
        "small-file".into()
    }
}

/// Run Git with `args` in `repo` with `stdin` as its input, and return its output.
fn git(repo: &Path, args: &[&str], stdin: &[u8]) -> TestResult<String> {
    let mut child = gix_testtools::git_command(repo)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child.stdin.take().expect("its input is piped").write_all(stdin)?;
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(format!(
            "git {args:?} failed with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

/// The path of the loose object with `id` in `repo`.
fn loose_path(repo: &Path, id: &ObjectId) -> PathBuf {
    let hex = id.to_string();
    repo.join(".git").join("objects").join(&hex[..2]).join(&hex[2..])
}

/// Remove a file that Git may have created read-only (loose objects are 0444, which Windows refuses to unlink while
/// the read-only attribute is set).
fn remove_git_file(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let mut perms = std::fs::metadata(path)?.permissions();
        if perms.readonly() {
            #[expect(
                clippy::permissions_set_readonly_false,
                reason = "Windows refuses to unlink Git's read-only loose objects until the read-only attribute is cleared"
            )]
            perms.set_readonly(false);
            std::fs::set_permissions(path, perms)?;
        }
    }
    std::fs::remove_file(path)
}

fn check_git_loose_objects_and_packs(hash_kind: gix_hash::Kind) -> TestResult {
    let tmp = gix_testtools::tempfile::TempDir::new()?;
    let repo = tmp.path();
    let format_arg = format!("--object-format={hash_kind}");
    git(repo, &["init", "-q", &format_arg], b"")?;
    let blobs = blobs();
    let paths: Vec<String> = (0..blobs.len()).map(|index| format!("blob-{index}.bin")).collect();
    for (path, blob) in paths.iter().zip(&blobs) {
        std::fs::write(repo.join(path), blob)?;
    }
    let sizes = blobs
        .iter()
        .map(|blob| proven_for(hash_kind, Kind::Blob, blob))
        .collect::<TestResult<Vec<_>>>()?;
    let hash_objects = |level: u32| -> TestResult<Vec<ObjectId>> {
        let compression = format!("core.looseCompression={level}");
        let mut args = vec!["-c", &compression, "hash-object", "-w", "--no-filters"];
        args.extend(paths.iter().map(String::as_str));
        let output = git(repo, &args, b"")?;
        Ok(output
            .lines()
            .map(|line| ObjectId::from_hex(line.as_bytes()))
            .collect::<Result<_, _>>()?)
    };

    for level in 0..=9 {
        for ((blob_id, size), path) in hash_objects(level)?.iter().zip(&sizes).zip(&paths) {
            assert_eq!(blob_id.kind(), hash_kind, "Git hashed with {hash_kind}");
            let loose_path = loose_path(repo, blob_id);
            let len = std::fs::metadata(&loose_path)?.len();
            assert!(
                len <= cap::loose_object(*size),
                "{hash_kind} level {level}: {path} takes {len} bytes as a loose object, within its cap of {}",
                cap::loose_object(*size)
            );
            // Then the next level writes it again.
            remove_git_file(&loose_path)?;
        }
    }

    let blob_ids = hash_objects(1)?;
    let mut num_deltas = 0;
    for level in 0..=9 {
        for offsets in [false, true] {
            num_deltas += check_pack(repo, hash_kind, level, offsets, &blob_ids, &sizes)?;
        }
    }
    assert!(num_deltas > 0, "{hash_kind}: Git stored versions of the file as deltas");
    Ok(())
}

#[test]
fn loose_objects_and_packs_that_git_writes_stay_within_their_caps() -> TestResult {
    check_git_loose_objects_and_packs(gix_hash::Kind::Sha1)
}

#[test]
fn sha256_loose_objects_and_packs_that_git_writes_stay_within_their_caps() -> TestResult {
    check_git_loose_objects_and_packs(gix_hash::Kind::Sha256)
}

/// Pack the blobs with `blob_ids` and the proven `sizes` in `repo` with Git, compressed at `level`, naming the bases of
/// deltas by their offsets if `offsets` is set and by their hashes otherwise. Check that each entry and the pack stay
/// within their caps, and return how many entries are deltas.
fn check_pack(
    repo: &Path,
    hash_kind: gix_hash::Kind,
    level: u32,
    offsets: bool,
    blob_ids: &[ObjectId],
    sizes: &[ProvenSize],
) -> TestResult<usize> {
    let compression = format!("pack.compression={level}");
    let mut args = vec!["-c", &compression, "pack-objects", "-q", "--no-reuse-object"];
    if offsets {
        args.push("--delta-base-offset");
    }
    let dir = format!("packs-{level}-{offsets}");
    std::fs::create_dir(repo.join(&dir))?;
    let prefix = format!("{dir}/pack");
    args.push(&prefix);
    let mut input = Vec::new();
    for (index, blob_id) in blob_ids.iter().enumerate() {
        writeln!(input, "{blob_id} {}", name(index))?;
    }
    let pack_name = git(repo, &args, &input)?;
    let index_path = repo.join(format!("{prefix}-{}.idx", pack_name.trim()));
    let index_arg = index_path
        .to_str()
        .expect("the temporary directory has a path in UTF-8");
    let listing = git(repo, &["verify-pack", "-v", index_arg], b"")?;

    let size_of: HashMap<ObjectId, ProvenSize> = blob_ids.iter().copied().zip(sizes.iter().copied()).collect();
    let mut waiting = cap::Waiting::default();
    for size in sizes {
        waiting.insert(*size);
    }
    let mut num_deltas = 0;
    // Each entry is listed as `<hash> <type> <size> <size in pack> <offset>`, followed by `<depth> <base>` for a delta,
    // whose size is that of its delta.
    for line in listing.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let Some(Ok(blob_id)) = fields.first().map(|field| ObjectId::from_hex(field.as_bytes())) else {
            continue;
        };
        let size = size_of[&blob_id];
        let (declared, in_pack): (u64, u64) = (fields[2].parse()?, fields[3].parse()?);
        let caps = if fields.len() == 7 {
            num_deltas += 1;
            waiting.delta(declared, size.size())?
        } else {
            waiting.whole(declared)?
        };
        assert!(
            in_pack <= caps.in_pack,
            "{hash_kind} level {level} (offsets={offsets}): the entry of {blob_id} takes {in_pack} bytes, within its cap of {}",
            caps.in_pack
        );
        assert!(waiting.remove(size), "each object is in the pack once");
    }
    assert!(
        waiting.is_empty(),
        "{hash_kind} level {level}: every object is in the pack"
    );
    let pack_len = std::fs::metadata(index_path.with_extension("pack"))?.len();
    let pack_cap = cap::pack(sizes.iter().copied()).expect("the cap of a few MiB fits into 64 bits");
    assert_eq!(
        Some(pack_cap),
        cap::pack_for(hash_kind, sizes.iter().copied()),
        "{hash_kind}: cap::pack matches cap::pack_for"
    );
    assert!(
        pack_len <= pack_cap,
        "{hash_kind} level {level} (offsets={offsets}): the pack takes {pack_len} bytes, within its cap of {pack_cap}"
    );
    Ok(num_deltas)
}

/// `data` compressed by `gix-zlib` at `level`.
fn compress(data: &[u8], level: i32) -> TestResult<Vec<u8>> {
    let compression = gix_zlib::Compression::new(level).expect("levels from 0 to 9 are valid");
    let mut out = gix_zlib::stream::deflate::Write::new(Vec::new(), compression);
    out.write_all(data)?;
    out.flush()?;
    Ok(out.into_inner())
}

#[test]
fn zlib_streams_of_gix_zlib_stay_within_the_bound_except_at_level_1() -> TestResult {
    let mut beyond = Vec::new();
    for level in 0..=9 {
        for len in [0, 1, 100, 16_384, 65_536, 1 << 20, 3 << 20] {
            let data = random_bytes(len, level as u64);
            let compressed = compress(&data, level)?;
            let bound = cap::deflate_bound(len as u64).expect("a few MiB fit into 64 bits");
            if compressed.len() as u64 > bound {
                beyond.push((level, len));
            }
        }
    }
    // At level 1, `zlib-rs` compresses like zlib-ng's quick strategy, with the fixed Huffman codes of deflate, which
    // take 8.44 bits for a random byte on average, and 9 bits at most. Stock zlib writes the data as it is instead.
    assert_eq!(
        beyond,
        [16_384, 65_536, 1 << 20, 3 << 20].map(|len| (1, len)),
        "only level 1 goes beyond the bound, once random data grows by more than its 13 bytes of slack"
    );
    Ok(())
}

/// Append `bytes` to `out` as lowercase hex.
fn write_hex(out: &mut Vec<u8>, bytes: &[u8]) -> std::io::Result<()> {
    for byte in bytes {
        write!(out, "{byte:02x}")?;
    }
    Ok(())
}

#[test]
fn a_stream_of_objects_stays_within_its_caps_also_compressed() -> TestResult {
    let blobs = blobs();
    for hash_kind in [gix_hash::Kind::Sha1, gix_hash::Kind::Sha256] {
        let mut stream = Vec::new();
        let mut sizes = Vec::new();
        for blob in &blobs {
            let blob_id = object_id_for(hash_kind, Kind::Blob, blob)?;
            let proof = gix_size_proof::Proof::new(hash_kind, Kind::Blob, blob);
            sizes.push(proof.verify(&blob_id, Kind::Blob, blob.len() as u64)?);
            // As pillar 12 sends an object: its size-proof line, its header line, its content and a newline.
            let len = blob.len();
            write!(stream, "proof {blob_id} blob {len} ")?;
            write_hex(&mut stream, proof.state.as_bytes())?;
            stream.push(b' ');
            write_hex(&mut stream, &proof.tail)?;
            writeln!(stream)?;
            writeln!(stream, "{blob_id} blob {len}")?;
            stream.extend_from_slice(blob);
            stream.push(b'\n');
        }
        let stream_cap = cap::object_stream(sizes).expect("the cap of a few MiB fits into 64 bits");
        assert!(
            stream.len() as u64 <= stream_cap,
            "{hash_kind}: the stream takes {} bytes, within its cap of {stream_cap}",
            stream.len()
        );
        let compressed = compress(&stream, 6)?;
        let in_transit = cap::in_transit(stream_cap).expect("the cap of a few MiB fits into 64 bits");
        assert!(
            compressed.len() as u64 <= in_transit,
            "{hash_kind}: compressed on the connection, the stream takes {} bytes, within its cap of {in_transit}",
            compressed.len()
        );
    }
    Ok(())
}
