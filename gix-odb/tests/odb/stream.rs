//! An object read as a stream gives what `git cat-file` gives of it, from its loose file, from a pack's entry that holds
//! it whole, and rebuilt in memory where a pack holds it as a delta; and a fault of its stored bytes in the middle of the
//! object is an error of a read, never a short read.
use std::{io::Read, path::Path};

use gix_hash::ObjectId;
use gix_odb::HeaderExt;
use gix_testtools::TestResult;

use crate::{odb_at, scripted_fixture_read_only};

/// The id of the object `name` of the fixture, and what Git gives of it.
fn expected(fixture: &Path, name: &str) -> TestResult<(ObjectId, Vec<u8>)> {
    let hex = std::fs::read_to_string(fixture.join("expected").join(format!("{name}.id")))?;
    let id = ObjectId::from_hex(hex.trim().as_bytes())?;
    Ok((id, std::fs::read(fixture.join("expected").join(name))?))
}

/// Read all of `stream`, `piece` bytes at a time at most.
fn read_in_pieces(stream: &mut gix_odb::Stream, piece: usize) -> std::io::Result<Vec<u8>> {
    let mut content = Vec::new();
    let mut buf = vec![0; piece];
    loop {
        let read = stream.read(&mut buf)?;
        if read == 0 {
            return Ok(content);
        }
        content.extend_from_slice(&buf[..read]);
    }
}

#[test]
fn a_stream_gives_what_git_gives_of_a_loose_object_a_packed_one_and_a_delta() -> TestResult {
    let fixture = scripted_fixture_read_only("make_streams.sh")?;
    let odb = odb_at(fixture.join("good/.git/objects"))?;
    let mut in_memory = Vec::new();
    for name in ["loose", "packed", "old", "new"] {
        let (id, git) = expected(&fixture, name)?;
        let mut stream = odb.try_stream(&id)?.ok_or("the object is there")?;
        assert_eq!(stream.kind(), gix_object::Kind::Blob, "{name}: its kind comes first");
        assert_eq!(stream.size(), git.len() as u64, "{name}: its size comes first");
        let is_delta = match odb.header(id)? {
            gix_odb::find::Header::Packed(found) => found.num_deltas > 0,
            gix_odb::find::Header::Loose { .. } => false,
        };
        assert_eq!(
            stream.held_in_memory(),
            is_delta,
            "{name}: an object is held in memory exactly where a pack holds it as a delta"
        );
        if stream.held_in_memory() {
            in_memory.push(name);
        }
        let content = read_in_pieces(&mut stream, 1000)?;
        assert!(content == git, "{name}: the stream gives what Git gives");
        assert_eq!(stream.read(&mut [0; 16])?, 0, "{name}: the stream ends with the object");
    }
    assert_eq!(in_memory.len(), 1, "one version of the file is a delta: {in_memory:?}");
    assert!(
        matches!(
            odb.header(expected(&fixture, "loose")?.0)?,
            gix_odb::find::Header::Loose { .. }
        ),
        "the loose object is loose"
    );
    assert!(
        matches!(
            odb.header(expected(&fixture, "packed")?.0)?,
            gix_odb::find::Header::Packed(found) if found.num_deltas == 0
        ),
        "the packed object is stored whole"
    );

    let missing = ObjectId::from_hex(&b"1".repeat(gix_testtools::object_hash().len_in_hex()))?;
    assert!(
        odb.try_stream(&missing)?.is_none(),
        "an object that isn't there has no stream"
    );
    Ok(())
}

#[test]
fn a_fault_in_the_middle_of_an_object_is_an_error_and_never_a_short_read() -> TestResult {
    let fixture = scripted_fixture_read_only("make_streams.sh")?;
    let odb = odb_at(fixture.join("faults/.git/objects"))?;
    for name in ["loose", "packed"] {
        let (id, git) = expected(&fixture, name)?;
        let mut stream = odb
            .try_stream(&id)?
            .ok_or("the object's header is whole, so its stream starts")?;
        assert_eq!(stream.size(), git.len() as u64, "{name}: its size comes first");
        let err = read_in_pieces(&mut stream, 1000).expect_err("the fault is told");
        assert_eq!(
            err.kind(),
            std::io::ErrorKind::InvalidData,
            "{name}: the fault is in the stored bytes: {err:?}"
        );
    }
    Ok(())
}
