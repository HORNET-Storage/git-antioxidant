//! Proofs have the lengths that pillar 3 measured, prove the real size of an object, and nothing else.

use gix_object::Kind;
use gix_size_proof::{Proof, State};
use gix_testtools::TestResult;

use crate::{object_id, object_id_for, random_bytes};

/// The initial SHA-1 state as 20 big-endian bytes.
const SHA1_INITIAL_BYTES: [u8; 20] = [
    0x67, 0x45, 0x23, 0x01, 0xef, 0xcd, 0xab, 0x89, 0x98, 0xba, 0xdc, 0xfe, 0x10, 0x32, 0x54, 0x76, 0xc3, 0xd2, 0xe1,
    0xf0,
];

/// The initial SHA-256 state as 32 big-endian bytes.
const SHA256_INITIAL_BYTES: [u8; 32] = [
    0x6a, 0x09, 0xe6, 0x67, 0xbb, 0x67, 0xae, 0x85, 0x3c, 0x6e, 0xf3, 0x72, 0xa5, 0x4f, 0xf5, 0x3a, 0x51, 0x0e, 0x52,
    0x7f, 0x9b, 0x05, 0x68, 0x8c, 0x1f, 0x83, 0xd9, 0xab, 0x5b, 0xe0, 0xcd, 0x19,
];

/// The number of bytes that SHA-1 or SHA-256 hashes for an object of `kind` and `size`: its header and its content.
fn hashed_len(kind: Kind, size: u64) -> u64 {
    gix_object::encode::loose_header(kind, size).len() as u64 + size
}

#[test]
fn proofs_are_as_long_as_pillar_3_measured() -> TestResult {
    let large = random_bytes(2_109_497, 1);
    let proof = Proof::sha1(Kind::Blob, &large);
    assert_eq!(
        proof,
        Proof::new(gix_hash::Kind::Sha1, Kind::Blob, &large),
        "Proof::sha1 delegates to Proof::new(Kind::Sha1, ...)"
    );
    assert_eq!(proof.hash_kind(), gix_hash::Kind::Sha1, "proof reports SHA-1");
    assert_eq!(
        proof.state.as_bytes().len() + proof.tail.len(),
        26,
        "the proof of the 2.1 MB file of pillar 3 is a 20-byte state and the last 6 bytes"
    );
    assert_eq!(proof.to_bytes().len(), 26, "serialized SHA-1 proof is 26 bytes");
    let blob_id = object_id(Kind::Blob, &large)?;
    let proven = proof.verify(&blob_id, Kind::Blob, 2_109_497)?;
    assert_eq!(proven.size(), 2_109_497, "the proof proves the size of the file");
    assert_eq!(
        proven.hash_kind(),
        gix_hash::Kind::Sha1,
        "proven size carries SHA-1 hash kind"
    );

    let small = random_bytes(29, 2);
    let proof = Proof::sha1(Kind::Blob, &small);
    assert_eq!(
        proof.state.as_bytes().len() + proof.tail.len(),
        57,
        "the proof of a 29-byte file is 57 bytes long, as pillar 3 measured"
    );
    assert_eq!(
        proof.tail,
        [b"blob 29\0".as_slice(), &small].concat(),
        "a file that fits into the last block is all in its proof"
    );
    let blob_id = object_id(Kind::Blob, &small)?;
    assert_eq!(
        proof.verify(&blob_id, Kind::Blob, 29)?.size(),
        29,
        "the proof proves the size of the file"
    );

    // Maximum length: 8-byte header ("blob 55\0") + 55-byte content = 63-byte tail -> 20 + 63 = 83 bytes.
    let max_tail = random_bytes(55, 3);
    let proof = Proof::sha1(Kind::Blob, &max_tail);
    assert_eq!(proof.to_bytes().len(), 83, "SHA-1 proof is at most 83 bytes");
    let blob_id = object_id(Kind::Blob, &max_tail)?;
    assert_eq!(proof.verify(&blob_id, Kind::Blob, 55)?.size(), 55);
    Ok(())
}

#[test]
fn sha256_proofs_are_as_long_as_pillar_3_measured() -> TestResult {
    let large = random_bytes(2_109_497, 1);
    let proof = Proof::sha256(Kind::Blob, &large);
    assert_eq!(
        proof,
        Proof::new(gix_hash::Kind::Sha256, Kind::Blob, &large),
        "Proof::sha256 delegates to Proof::new(Kind::Sha256, ...)"
    );
    assert_eq!(proof.hash_kind(), gix_hash::Kind::Sha256, "proof reports SHA-256");
    assert_eq!(proof.state.as_bytes().len(), 32, "SHA-256 state is 32 bytes");
    assert_eq!(
        proof.state.as_bytes().len() + proof.tail.len(),
        38,
        "the SHA-256 proof of the 2.1 MB file is a 32-byte state and the last 6 bytes"
    );
    assert_eq!(proof.to_bytes().len(), 38, "serialized SHA-256 proof is 38 bytes");
    let blob_id = object_id_for(gix_hash::Kind::Sha256, Kind::Blob, &large)?;
    let proven = proof.verify(&blob_id, Kind::Blob, 2_109_497)?;
    assert_eq!(proven.size(), 2_109_497, "the proof proves the size of the file");
    assert_eq!(
        proven.hash_kind(),
        gix_hash::Kind::Sha256,
        "proven size carries SHA-256 hash kind"
    );

    let small = random_bytes(29, 2);
    let proof = Proof::sha256(Kind::Blob, &small);
    assert_eq!(
        proof.state.as_bytes().len() + proof.tail.len(),
        69,
        "the SHA-256 proof of a 29-byte file is 32-byte state + 37-byte tail = 69 bytes"
    );
    assert_eq!(
        proof.tail,
        [b"blob 29\0".as_slice(), &small].concat(),
        "a file that fits into the last block is all in its proof"
    );
    let blob_id = object_id_for(gix_hash::Kind::Sha256, Kind::Blob, &small)?;
    assert_eq!(
        proof.verify(&blob_id, Kind::Blob, 29)?.size(),
        29,
        "the proof proves the size of the file"
    );

    // Maximum length: 8-byte header ("blob 55\0") + 55-byte content = 63-byte tail -> 32 + 63 = 95 bytes.
    let max_tail = random_bytes(55, 3);
    let proof = Proof::sha256(Kind::Blob, &max_tail);
    assert_eq!(proof.to_bytes().len(), 95, "SHA-256 proof is at most 95 bytes");
    let blob_id = object_id_for(gix_hash::Kind::Sha256, Kind::Blob, &max_tail)?;
    assert_eq!(proof.verify(&blob_id, Kind::Blob, 55)?.size(), 55);
    Ok(())
}

fn check_claims_one_byte_off_and_of_50_gb_are_refused(hash_kind: gix_hash::Kind) -> TestResult {
    let content = random_bytes(2_109_497, 1);
    let blob_id = object_id_for(hash_kind, Kind::Blob, &content)?;
    let proof = Proof::new(hash_kind, Kind::Blob, &content);
    for claim in [2_109_496, 2_109_498, 50_000_000_000] {
        let err = proof
            .verify(&blob_id, Kind::Blob, claim)
            .expect_err("the claim isn't the size of the file");
        assert!(
            err.is_corrupted(),
            "{hash_kind}: a false claim of {claim} bytes is the relay's fault: {err}"
        );

        let mut forged = proof.clone();
        forged.tail.resize((hashed_len(Kind::Blob, claim) % 64) as usize, 0);
        let err = forged
            .verify(&blob_id, Kind::Blob, claim)
            .expect_err("the claim isn't the size of the file");
        assert!(
            err.is_corrupted(),
            "{hash_kind}: a forged tail for {claim} bytes is corrupted: {err}"
        );
        assert!(
            err.to_string().contains("doesn't hash to it"),
            "{hash_kind}: a tail as long as {claim} bytes leave still gives another hash, as the length goes into the last step: {err}"
        );
    }
    Ok(())
}

#[test]
fn claims_one_byte_off_and_of_50_gb_are_refused() -> TestResult {
    check_claims_one_byte_off_and_of_50_gb_are_refused(gix_hash::Kind::Sha1)
}

#[test]
fn sha256_claims_one_byte_off_and_of_50_gb_are_refused() -> TestResult {
    check_claims_one_byte_off_and_of_50_gb_are_refused(gix_hash::Kind::Sha256)
}

fn check_every_length_of_the_tail_is_proven_for_every_kind(
    hash_kind: gix_hash::Kind,
    initial_state: State,
    max_bytes: usize,
) -> TestResult {
    for kind in [Kind::Blob, Kind::Tree, Kind::Commit, Kind::Tag] {
        // Up to three blocks, so that every length of the tail occurs, with the padding in one block and in two.
        for size in 0..200_u64 {
            let content = random_bytes(size as usize, size);
            let id = object_id_for(hash_kind, kind, &content)?;
            let proof = Proof::new(hash_kind, kind, &content);
            let len = hashed_len(kind, size);
            assert_eq!(
                proof.hash_kind(),
                hash_kind,
                "{hash_kind} {kind} of {size} bytes: proof carries its hash kind"
            );
            assert_eq!(
                proof.tail.len() as u64,
                len % 64,
                "{hash_kind} {kind} of {size} bytes: the tail is what follows the whole blocks"
            );
            let raw = proof.to_bytes();
            assert!(
                raw.len() <= max_bytes,
                "{hash_kind} {kind} of {size} bytes: serialized proof fits within {max_bytes} bytes"
            );
            assert_eq!(
                Proof::from_bytes(hash_kind, &raw)?,
                proof,
                "{hash_kind} {kind} of {size} bytes: to_bytes/from_bytes roundtrips"
            );
            let proven = proof.verify(&id, kind, size)?;
            assert_eq!(
                proven.size(),
                size,
                "{hash_kind} {kind} of {size} bytes: the proof proves its size"
            );
            assert_eq!(
                proven.kind(),
                kind,
                "{hash_kind} {kind} of {size} bytes: the proof proves its size for its kind"
            );
            assert_eq!(
                proven.hash_kind(),
                hash_kind,
                "{hash_kind} {kind} of {size} bytes: proven size carries its hash kind"
            );
            let err = proof
                .verify(&id, kind, size + 64)
                .expect_err("the proof doesn't prove 64 bytes more, whose tail can be as long");
            assert!(
                err.is_corrupted(),
                "{hash_kind} {kind} of {size} bytes: +64 byte forgery is corrupted: {err}"
            );
            if len < 64 {
                assert_eq!(
                    proof.state, initial_state,
                    "{hash_kind} {kind} of {size} bytes: without a whole block, the state is the initial state"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn every_length_of_the_tail_is_proven_for_every_kind() -> TestResult {
    check_every_length_of_the_tail_is_proven_for_every_kind(gix_hash::Kind::Sha1, State::Sha1(SHA1_INITIAL_BYTES), 83)
}

#[test]
fn sha256_every_length_of_the_tail_is_proven_for_every_kind() -> TestResult {
    check_every_length_of_the_tail_is_proven_for_every_kind(
        gix_hash::Kind::Sha256,
        State::Sha256(SHA256_INITIAL_BYTES),
        95,
    )
}

fn check_changed_proofs_and_proofs_of_other_objects_are_refused(hash_kind: gix_hash::Kind) -> TestResult {
    let content = random_bytes(1000, 7);
    let blob_id = object_id_for(hash_kind, Kind::Blob, &content)?;
    let proof = Proof::new(hash_kind, Kind::Blob, &content);
    let mut changed_first_state_byte = proof.clone();
    match &mut changed_first_state_byte.state {
        State::Sha1(bytes) => bytes[0] ^= 1,
        State::Sha256(bytes) => bytes[0] ^= 1,
    }
    let mut changed_last_state_byte = proof.clone();
    match &mut changed_last_state_byte.state {
        State::Sha1(bytes) => bytes[19] ^= 1,
        State::Sha256(bytes) => bytes[31] ^= 1,
    }
    let mut changed_tail = proof.clone();
    changed_tail.tail[0] ^= 1;
    for (changed, what) in [
        (changed_first_state_byte, "first state byte"),
        (changed_last_state_byte, "last state byte"),
        (changed_tail, "tail"),
    ] {
        let err = changed
            .verify(&blob_id, Kind::Blob, 1000)
            .expect_err("a bit flip gives another hash");
        assert!(
            err.is_corrupted(),
            "{hash_kind}: a changed {what} is refused as corrupted: {err}"
        );
    }
    let other_blob_id = object_id_for(hash_kind, Kind::Blob, &random_bytes(1000, 8))?;
    let err = proof
        .verify(&other_blob_id, Kind::Blob, 1000)
        .expect_err("the proof of another blob of the same size proves nothing");
    assert!(
        err.is_corrupted(),
        "{hash_kind}: proof for another object is refused as corrupted: {err}"
    );
    Ok(())
}

#[test]
fn changed_proofs_and_proofs_of_other_objects_are_refused() -> TestResult {
    check_changed_proofs_and_proofs_of_other_objects_are_refused(gix_hash::Kind::Sha1)
}

#[test]
fn sha256_changed_proofs_and_proofs_of_other_objects_are_refused() -> TestResult {
    check_changed_proofs_and_proofs_of_other_objects_are_refused(gix_hash::Kind::Sha256)
}

fn check_proof_proves_hashed_length_and_not_type(hash_kind: gix_hash::Kind) -> TestResult {
    let content = random_bytes(1000, 7);
    let blob_id = object_id_for(hash_kind, Kind::Blob, &content)?;
    let proof = Proof::new(hash_kind, Kind::Blob, &content);
    // The header is in the blocks that the state stands for, so the proof can't tell the type. For another type, the
    // size whose header and content are as long passes as well, but no object of another type has the hash, which the
    // client checks when the object arrives.
    assert_eq!(
        proof.verify(&blob_id, Kind::Tree, 1000)?.size(),
        1000,
        "a tree of the same size has a header of the same length"
    );
    assert_eq!(
        proof.verify(&blob_id, Kind::Commit, 999)?.size(),
        999,
        "`commit 999` is as long as `blob 1000`"
    );
    Ok(())
}

#[test]
fn a_proof_proves_the_length_that_sha1_hashes_and_not_the_type() -> TestResult {
    check_proof_proves_hashed_length_and_not_type(gix_hash::Kind::Sha1)
}

#[test]
fn a_proof_proves_the_length_that_sha256_hashes_and_not_the_type() -> TestResult {
    check_proof_proves_hashed_length_and_not_type(gix_hash::Kind::Sha256)
}

fn check_oversized_objects_are_refused(hash_kind: gix_hash::Kind) -> TestResult {
    let blob_id = object_id_for(hash_kind, Kind::Blob, b"")?;
    let proof = Proof::new(hash_kind, Kind::Blob, b"");
    for size in [u64::MAX / 8, u64::MAX] {
        let err = proof
            .verify(&blob_id, Kind::Blob, size)
            .expect_err("the hash function hashes fewer than 2^64 bits");
        assert!(err.is_corrupted(), "{hash_kind}: no object has {size} bytes: {err}");
    }
    Ok(())
}

#[test]
fn sizes_that_sha1_does_not_hash_are_refused() -> TestResult {
    check_oversized_objects_are_refused(gix_hash::Kind::Sha1)
}

#[test]
fn sizes_that_sha256_does_not_hash_are_refused() -> TestResult {
    check_oversized_objects_are_refused(gix_hash::Kind::Sha256)
}

#[test]
fn cross_algorithm_mismatches_are_refused() -> TestResult {
    for content in [b"".as_slice(), &random_bytes(100, 9)] {
        let sha1_id = object_id_for(gix_hash::Kind::Sha1, Kind::Blob, content)?;
        let sha256_id = object_id_for(gix_hash::Kind::Sha256, Kind::Blob, content)?;
        let sha1_proof = Proof::sha1(Kind::Blob, content);
        let sha256_proof = Proof::sha256(Kind::Blob, content);

        let err = sha1_proof
            .verify(&sha256_id, Kind::Blob, content.len() as u64)
            .expect_err("a SHA-1 proof must not verify against a SHA-256 hash");
        assert!(
            err.is_corrupted(),
            "SHA-1 proof vs SHA-256 oid is refused as corrupted: {err}"
        );

        let err = sha256_proof
            .verify(&sha1_id, Kind::Blob, content.len() as u64)
            .expect_err("a SHA-256 proof must not verify against a SHA-1 hash");
        assert!(
            err.is_corrupted(),
            "SHA-256 proof vs SHA-1 oid is refused as corrupted: {err}"
        );
    }
    Ok(())
}

#[test]
fn state_and_proof_bytes_roundtrip_and_reject_invalid_lengths() -> TestResult {
    // State::from_bytes
    let sha1_state = State::from_bytes(gix_hash::Kind::Sha1, &SHA1_INITIAL_BYTES)?;
    assert_eq!(sha1_state.kind(), gix_hash::Kind::Sha1);
    assert_eq!(sha1_state.as_bytes(), &SHA1_INITIAL_BYTES);
    for bad_len in [0_usize, 19, 21, 32] {
        let err = State::from_bytes(gix_hash::Kind::Sha1, &vec![0; bad_len])
            .expect_err("wrong byte length for SHA-1 state must fail");
        assert!(err.is_corrupted(), "SHA-1 state len {bad_len} is corrupted: {err}");
    }

    let sha256_state = State::from_bytes(gix_hash::Kind::Sha256, &SHA256_INITIAL_BYTES)?;
    assert_eq!(sha256_state.kind(), gix_hash::Kind::Sha256);
    assert_eq!(sha256_state.as_bytes(), &SHA256_INITIAL_BYTES);
    for bad_len in [0_usize, 20, 31, 33] {
        let err = State::from_bytes(gix_hash::Kind::Sha256, &vec![0; bad_len])
            .expect_err("wrong byte length for SHA-256 state must fail");
        assert!(err.is_corrupted(), "SHA-256 state len {bad_len} is corrupted: {err}");
    }

    // Proof::from_bytes boundary checks: empty tail and 63-byte tail succeed; short or >=64-byte tail fail.
    for (hash_kind, state_len, bad_lens) in [
        (gix_hash::Kind::Sha1, 20_usize, [0_usize, 19, 84, 95].as_slice()),
        (gix_hash::Kind::Sha256, 32_usize, [0_usize, 20, 31, 96, 128].as_slice()),
    ] {
        for tail_len in [0_usize, 1, 55, 56, 63] {
            let bytes = random_bytes(state_len + tail_len, (state_len + tail_len) as u64);
            let parsed = Proof::from_bytes(hash_kind, &bytes)?;
            assert_eq!(parsed.hash_kind(), hash_kind);
            assert_eq!(parsed.state.as_bytes(), &bytes[..state_len]);
            assert_eq!(parsed.tail, &bytes[state_len..]);
            assert_eq!(parsed.to_bytes(), bytes, "to_bytes matches original input");
        }
        for &bad_len in bad_lens {
            let err =
                Proof::from_bytes(hash_kind, &vec![0; bad_len]).expect_err("invalid serialized proof length must fail");
            assert!(
                err.is_corrupted(),
                "{hash_kind} proof len {bad_len} is refused as corrupted: {err}"
            );
        }
    }
    // A manually constructed proof with a 64-byte tail is rejected by verify() as corrupted.
    for hash_kind in [gix_hash::Kind::Sha1, gix_hash::Kind::Sha256] {
        let blob_id = object_id_for(hash_kind, Kind::Blob, b"")?;
        let mut oversized_tail = Proof::new(hash_kind, Kind::Blob, b"");
        oversized_tail.tail.resize(64, 0);
        let err = oversized_tail
            .verify(&blob_id, Kind::Blob, 0)
            .expect_err("a 64-byte tail can never match any object's remainder mod 64");
        assert!(err.is_corrupted(), "{hash_kind}: 64-byte tail is corrupted: {err}");
    }
    Ok(())
}

#[test]
fn streaming_builder_matches_one_shot_proof_for_sha1_and_sha256() -> TestResult {
    let data = random_bytes(1_000, 42);
    for hash_kind in [gix_hash::Kind::Sha1, gix_hash::Kind::Sha256] {
        let expected = Proof::new(hash_kind, Kind::Blob, &data);
        for chunk_len in [1_usize, 7, 63, 64, 65, 257] {
            let mut builder = Proof::builder(hash_kind, Kind::Blob, data.len() as u64);
            for chunk in data.chunks(chunk_len) {
                builder.update(chunk);
            }
            assert_eq!(
                builder.finish(),
                expected,
                "{hash_kind} streaming builder with chunk_len={chunk_len} matches Proof::new"
            );
        }
    }
    Ok(())
}
