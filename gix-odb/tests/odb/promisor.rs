//! A store asks its promisor for objects that none of its object directories hold, as Git does in a partial clone.

use std::{
    io::Write as _,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use gix_error::{ErrorExt, ResultExt};
use gix_hash::ObjectId;
use gix_object::{Exists, Find, FindExt, FindHeader};
use gix_testtools::fixture_path;

use crate::hex_to_id;

/// The fixture's pack that holds [`blob_id()`].
const PACK: &str = "pack-c0438c19fb16422b6bbcce24387b3264416d485b";

/// An 860-byte blob in the fixture's pack [`PACK`].
fn blob_id() -> ObjectId {
    hex_to_id("dd25c539efbb0ab018caa4cda2d133285634e9b5")
}

fn blob_header() -> gix_object::Header {
    gix_object::Header {
        kind: gix_object::Kind::Blob,
        size: 860,
    }
}

/// Another blob in the fixture's pack [`PACK`].
fn other_blob_id() -> ObjectId {
    hex_to_id("5791e657e9a0c22081f4f42b9d8ca5b3c536baf2")
}

/// Copy the fixture's pack [`PACK`] into `pack_dir`. Like Git, write the pack before its index, so that no reader finds
/// an index without its pack.
fn copy_pack(pack_dir: &Path) -> std::io::Result<()> {
    for extension in ["pack", "idx"] {
        let file_name = format!("{PACK}.{extension}");
        std::fs::copy(fixture_path("objects/pack").join(&file_name), pack_dir.join(&file_name))?;
    }
    Ok(())
}

/// What a [`TestPromisor`] does when it's asked for objects.
#[derive(Clone, Copy, Debug)]
enum Behavior {
    /// Copy the fixture's pack [`PACK`] into its pack directory, and say that objects were added.
    AddPack,
    /// Add nothing, and say so.
    AddNothing,
    /// Add nothing, but say that objects were added.
    ClaimToAdd,
    /// Fail, as a promisor does that can't reach any of its sources.
    Fail,
}

/// A promisor that records what it's asked for.
struct TestPromisor {
    behavior: Behavior,
    /// Where [`Behavior::AddPack`] puts the pack, which may belong to an alternate of the store.
    pack_dir: PathBuf,
    /// The headers it knows without fetching their objects.
    headers: Vec<(ObjectId, gix_object::Header)>,
    requests: Mutex<Vec<Vec<ObjectId>>>,
}

impl TestPromisor {
    fn new(behavior: Behavior, pack_dir: PathBuf) -> Arc<Self> {
        Self::with_headers(behavior, pack_dir, Vec::new())
    }

    fn with_headers(behavior: Behavior, pack_dir: PathBuf, headers: Vec<(ObjectId, gix_object::Header)>) -> Arc<Self> {
        Arc::new(TestPromisor {
            behavior,
            pack_dir,
            headers,
            requests: Mutex::default(),
        })
    }

    fn requests(&self) -> Vec<Vec<ObjectId>> {
        self.requests
            .lock()
            .expect("no test panicked while holding the lock")
            .clone()
    }
}

impl gix_odb::Promisor for TestPromisor {
    fn fetch(&self, ids: &[ObjectId]) -> gix_error::Result<bool> {
        self.requests
            .lock()
            .expect("no test panicked while holding the lock")
            .push(ids.to_vec());
        match self.behavior {
            Behavior::AddPack => {
                copy_pack(&self.pack_dir).or_raise(|| gix_error::message("The test pack could not be copied"))?;
                Ok(true)
            }
            Behavior::AddNothing => Ok(false),
            Behavior::ClaimToAdd => Ok(true),
            Behavior::Fail => Err(gix_error::message("None of the sources could be reached").raise()),
        }
    }

    fn header_of_missing(&self, id: &gix_hash::oid) -> gix_error::Result<Option<gix_object::Header>> {
        Ok(self
            .headers
            .iter()
            .find(|(known_id, _)| *known_id == id)
            .map(|(_, header)| *header))
    }
}

/// Create an empty pack directory in the object directory `objects_dir`, and return its path.
fn empty_pack_dir(objects_dir: &Path) -> std::io::Result<PathBuf> {
    let pack_dir = objects_dir.join("pack");
    std::fs::create_dir_all(&pack_dir)?;
    Ok(pack_dir)
}

/// Open a store at `objects_dir` that asks `promisor` for missing objects.
fn store_with(objects_dir: &Path, promisor: &Arc<TestPromisor>) -> std::io::Result<gix_odb::Handle> {
    gix_odb::at_opts(
        objects_dir,
        gix_hash::Kind::Sha1,
        [],
        gix_odb::store::init::Options {
            promisor: Some(promisor.clone() as Arc<dyn gix_odb::Promisor>),
            ..Default::default()
        },
    )
}

#[test]
fn a_missing_object_is_fetched_and_then_found() -> gix_testtools::TestResult {
    let dir = gix_testtools::tempfile::tempdir()?;
    let promisor = TestPromisor::new(Behavior::AddPack, empty_pack_dir(dir.path())?);
    let store = store_with(dir.path(), &promisor)?;

    let mut buf = Vec::new();
    let blob = store.find(&blob_id(), &mut buf)?;
    assert_eq!(
        (blob.kind, blob.data.len() as u64),
        (blob_header().kind, blob_header().size),
        "the object is read from the pack that the promisor added"
    );
    assert_eq!(
        promisor.requests(),
        [vec![blob_id()]],
        "the store asked for the missing object alone"
    );

    store.find(&blob_id(), &mut buf)?;
    assert_eq!(
        promisor.requests().len(),
        1,
        "an object that the store holds isn't asked for again"
    );
    Ok(())
}

#[test]
fn a_header_lookup_fetches_a_missing_object_too() -> gix_testtools::TestResult {
    let dir = gix_testtools::tempfile::tempdir()?;
    let promisor = TestPromisor::new(Behavior::AddPack, empty_pack_dir(dir.path())?);
    let store = store_with(dir.path(), &promisor)?;

    assert_eq!(
        FindHeader::try_header(&store, &blob_id())?,
        Some(blob_header()),
        "the header is read from the pack that the promisor added"
    );
    assert_eq!(
        promisor.requests(),
        [vec![blob_id()]],
        "the store asked for the missing object alone"
    );
    Ok(())
}

#[test]
fn headers_that_the_promisor_knows_need_no_fetch() -> gix_testtools::TestResult {
    let dir = gix_testtools::tempfile::tempdir()?;
    let promisor = TestPromisor::with_headers(
        Behavior::AddPack,
        empty_pack_dir(dir.path())?,
        vec![(blob_id(), blob_header())],
    );
    let store = store_with(dir.path(), &promisor)?;

    assert_eq!(
        FindHeader::try_header(&store, &blob_id())?,
        Some(blob_header()),
        "the promisor knew the header"
    );
    assert_eq!(
        gix_odb::Header::try_header(&store, &blob_id())?,
        Some(gix_odb::find::Header::Loose {
            kind: blob_header().kind,
            size: blob_header().size,
        }),
        "a header from the promisor isn't in a pack"
    );
    assert!(promisor.requests().is_empty(), "no object was fetched for its header");

    let mut buf = Vec::new();
    store.find(&blob_id(), &mut buf)?;
    assert_eq!(
        promisor.requests(),
        [vec![blob_id()]],
        "reading the object itself fetches it"
    );
    Ok(())
}

#[test]
fn each_lookup_asks_once_and_reports_the_object_missing_if_nothing_was_added() -> gix_testtools::TestResult {
    for behavior in [Behavior::AddNothing, Behavior::ClaimToAdd] {
        let dir = gix_testtools::tempfile::tempdir()?;
        let promisor = TestPromisor::new(behavior, empty_pack_dir(dir.path())?);
        let store = store_with(dir.path(), &promisor)?;

        let mut buf = Vec::new();
        assert!(
            store.try_find(&blob_id(), &mut buf)?.is_none(),
            "{behavior:?}: the object stays missing"
        );
        assert_eq!(
            FindHeader::try_header(&store, &blob_id())?,
            None,
            "{behavior:?}: so does its header"
        );
        assert_eq!(
            promisor.requests(),
            [vec![blob_id()], vec![blob_id()]],
            "{behavior:?}: each lookup asked once, even where the promisor claimed to add objects"
        );
    }
    Ok(())
}

#[test]
fn existence_checks_and_abbreviated_ids_never_ask() -> gix_testtools::TestResult {
    let dir = gix_testtools::tempfile::tempdir()?;
    let promisor = TestPromisor::new(Behavior::AddPack, empty_pack_dir(dir.path())?);
    let store = store_with(dir.path(), &promisor)?;

    assert!(
        !store.exists(&blob_id()),
        "an existence check reports the object missing"
    );
    assert!(
        !store.exists_without_refresh(&blob_id()),
        "so does a check that doesn't refresh"
    );
    assert!(
        store
            .lookup_prefix(gix_hash::Prefix::new(&blob_id(), 7)?, None)?
            .is_none(),
        "an abbreviated id names only objects that are present"
    );
    assert!(promisor.requests().is_empty(), "none of these asked the promisor");
    Ok(())
}

#[test]
fn handles_that_dont_fetch_missing_objects_never_ask() -> gix_testtools::TestResult {
    let dir = gix_testtools::tempfile::tempdir()?;
    let promisor = TestPromisor::new(Behavior::AddPack, empty_pack_dir(dir.path())?);
    let mut store = store_with(dir.path(), &promisor)?;
    store.fetch_missing = false;

    let mut buf = Vec::new();
    for handle in [&store, &store.clone()] {
        assert!(
            handle.try_find(&blob_id(), &mut buf)?.is_none(),
            "the object is reported missing"
        );
        assert_eq!(FindHeader::try_header(handle, &blob_id())?, None, "so is its header");
    }
    assert!(
        promisor.requests().is_empty(),
        "neither the handle nor its clone asked the promisor"
    );
    Ok(())
}

#[test]
fn fetched_objects_are_found_whatever_the_refresh_mode() -> gix_testtools::TestResult {
    let dir = gix_testtools::tempfile::tempdir()?;
    let promisor = TestPromisor::new(Behavior::AddPack, empty_pack_dir(dir.path())?);
    let mut store = store_with(dir.path(), &promisor)?;
    store.refresh_never();

    let mut buf = Vec::new();
    assert_eq!(
        store.find(&blob_id(), &mut buf)?.kind,
        blob_header().kind,
        "the store read the disk again after the fetch, even though it otherwise never does"
    );
    assert_eq!(promisor.requests().len(), 1, "one fetch was enough");
    Ok(())
}

#[test]
fn objects_fetched_into_an_alternate_are_found() -> gix_testtools::TestResult {
    let dir = gix_testtools::tempfile::tempdir()?;
    let objects_dir = dir.path().join("objects");
    std::fs::create_dir_all(objects_dir.join("info"))?;
    let shared_objects_dir = dir.path().join("shared-objects");
    let promisor = TestPromisor::new(Behavior::AddPack, empty_pack_dir(&shared_objects_dir)?);
    std::fs::write(
        objects_dir.join("info/alternates"),
        shared_objects_dir.to_str().expect("valid UTF-8"),
    )?;
    let store = store_with(&objects_dir, &promisor)?;

    let mut buf = Vec::new();
    assert_eq!(
        store.find(&blob_id(), &mut buf)?.kind,
        blob_header().kind,
        "the store found the pack that the promisor put into its alternate"
    );
    assert_eq!(promisor.requests().len(), 1, "one fetch was enough");
    Ok(())
}

#[test]
fn a_failed_fetch_is_an_error_and_not_a_missing_object() -> gix_testtools::TestResult {
    let dir = gix_testtools::tempfile::tempdir()?;
    let promisor = TestPromisor::new(Behavior::Fail, empty_pack_dir(dir.path())?);
    let store = store_with(dir.path(), &promisor)?;

    let mut buf = Vec::new();
    let err = store
        .try_find(&blob_id(), &mut buf)
        .expect_err("the promisor's failure is passed on");
    assert_eq!(
        err.to_string(),
        "None of the sources could be reached",
        "the error is the promisor's own"
    );
    assert!(!err.is_not_found(), "a failed fetch isn't a missing object");

    let err = FindHeader::try_header(&store, &blob_id()).expect_err("header lookups pass it on too");
    assert!(!err.is_not_found(), "a failed fetch isn't a missing header either");

    let err = Find::prefetch(&store, &[blob_id()]).expect_err("prefetches pass it on too");
    assert_eq!(err.to_string(), "None of the sources could be reached");
    Ok(())
}

#[test]
fn a_missing_delta_base_is_not_fetched() -> gix_testtools::TestResult {
    let dir = gix_testtools::tempfile::tempdir()?;
    let pack_dir = empty_pack_dir(dir.path())?;
    let target_blob_id = write_pack_without_delta_base(&pack_dir, b"base", b"target")?;
    let promisor = TestPromisor::new(Behavior::AddPack, pack_dir);
    let store = store_with(dir.path(), &promisor)?;

    let mut buf = Vec::new();
    let err = store
        .try_find(&target_blob_id, &mut buf)
        .expect_err("the object's delta base is missing");
    assert!(err.is_not_found(), "the delta base is reported missing");
    assert!(
        promisor.requests().is_empty(),
        "a stored pack must hold every delta base it needs, so none is fetched"
    );
    Ok(())
}

#[test]
fn prefetch_asks_once_for_the_objects_that_are_missing() -> gix_testtools::TestResult {
    let dir = gix_testtools::tempfile::tempdir()?;
    let promisor = TestPromisor::new(Behavior::AddPack, empty_pack_dir(dir.path())?);
    let store = store_with(dir.path(), &promisor)?;
    let present_blob_id = gix_object::Write::write_buf(&store, gix_object::Kind::Blob, b"present")?;

    Find::prefetch(&store, &[blob_id(), present_blob_id, other_blob_id(), blob_id()])?;
    assert_eq!(
        promisor.requests(),
        [vec![blob_id(), other_blob_id()]],
        "one request for the missing objects, each once, in the order given"
    );

    let mut buf = Vec::new();
    for id in [blob_id(), other_blob_id()] {
        store.find(&id, &mut buf)?;
    }
    assert_eq!(
        promisor.requests().len(),
        1,
        "the prefetched objects are read without asking again"
    );
    Ok(())
}

#[test]
fn prefetch_looks_for_objects_stored_since_the_last_refresh_before_asking() -> gix_testtools::TestResult {
    let dir = gix_testtools::tempfile::tempdir()?;
    let pack_dir = empty_pack_dir(dir.path())?;
    let promisor = TestPromisor::new(Behavior::AddPack, pack_dir.clone());
    let store = store_with(dir.path(), &promisor)?;
    assert!(
        !store.exists_without_refresh(&blob_id()),
        "the store has read the empty pack directory"
    );

    copy_pack(&pack_dir)?;
    Find::prefetch(&store, &[blob_id()])?;
    assert!(
        promisor.requests().is_empty(),
        "as a lookup does, the store read the pack directory again and found the object there"
    );
    Ok(())
}

#[test]
fn prefetch_reaches_the_promisor_through_every_wrapper() -> gix_testtools::TestResult {
    let dir = gix_testtools::tempfile::tempdir()?;
    let promisor = TestPromisor::new(Behavior::AddNothing, empty_pack_dir(dir.path())?);
    let store = store_with(dir.path(), &promisor)?;
    let ids = [blob_id()];

    Find::prefetch(&store, &ids)?;
    gix_pack::Find::prefetch(&store, &ids)?;
    Find::prefetch(&*store, &ids)?;
    Find::prefetch(&&store, &ids)?;
    Find::prefetch(&std::rc::Rc::new(store.clone()), &ids)?;
    Find::prefetch(&Box::new(store.clone()), &ids)?;
    #[expect(
        clippy::arc_with_non_send_sync,
        reason = "the handle stays on this thread, as only the forwarding of `Arc` is tested"
    )]
    let in_arc = Arc::new(store.clone());
    Find::prefetch(&in_arc, &ids)?;
    Find::prefetch(&store as &dyn Find, &ids)?;
    assert_eq!(
        promisor.requests(),
        vec![ids.to_vec(); 8],
        "the cache, the handle within it, a reference, an `Rc`, a `Box`, an `Arc` and a trait object pass it on"
    );

    let proxy = gix_odb::memory::Proxy::new(store.clone(), gix_hash::Kind::Sha1);
    let in_memory_blob_id = gix_object::Write::write_buf(&proxy, gix_object::Kind::Blob, b"in memory")?;
    Find::prefetch(&proxy, &[in_memory_blob_id, blob_id()])?;
    assert_eq!(
        promisor.requests().last(),
        Some(&vec![blob_id()]),
        "a proxy passes it on without the objects it holds in memory"
    );
    Ok(())
}

#[test]
fn prefetch_asks_nothing_if_no_object_is_missing_or_fetching_is_off() -> gix_testtools::TestResult {
    let dir = gix_testtools::tempfile::tempdir()?;
    let promisor = TestPromisor::new(Behavior::AddPack, empty_pack_dir(dir.path())?);
    let mut store = store_with(dir.path(), &promisor)?;
    let present_blob_id = gix_object::Write::write_buf(&store, gix_object::Kind::Blob, b"present")?;

    Find::prefetch(&store, &[present_blob_id])?;
    Find::prefetch(&store, &[])?;
    store.fetch_missing = false;
    Find::prefetch(&store, &[blob_id()])?;
    assert!(promisor.requests().is_empty(), "none of these asked the promisor");
    Ok(())
}

#[test]
fn prefetch_asks_for_the_replacements_that_lookups_read() -> gix_testtools::TestResult {
    let dir = gix_testtools::tempfile::tempdir()?;
    let promisor = TestPromisor::new(Behavior::AddNothing, empty_pack_dir(dir.path())?);
    let replaced_blob_id = other_blob_id();
    let mut store = gix_odb::at_opts(
        dir.path(),
        gix_hash::Kind::Sha1,
        [(replaced_blob_id, blob_id())],
        gix_odb::store::init::Options {
            promisor: Some(promisor.clone() as Arc<dyn gix_odb::Promisor>),
            ..Default::default()
        },
    )?;

    Find::prefetch(&store, &[replaced_blob_id])?;
    store.ignore_replacements = true;
    Find::prefetch(&store, &[replaced_blob_id])?;
    assert_eq!(
        promisor.requests(),
        [vec![blob_id()], vec![replaced_blob_id]],
        "the replacement is asked for, unless the handle ignores replacements"
    );
    Ok(())
}

/// Write a pack into `pack_dir` that holds `target` only as a delta against `base`, which the pack doesn't hold,
/// along with its index. Return the id of `target`.
fn write_pack_without_delta_base(pack_dir: &Path, base: &[u8], target: &[u8]) -> gix_testtools::Result<ObjectId> {
    let object_hash = gix_hash::Kind::Sha1;
    let base_blob_id = gix_object::compute_hash(object_hash, gix_object::Kind::Blob, base)?;
    let target_blob_id = gix_object::compute_hash(object_hash, gix_object::Kind::Blob, target)?;

    // The sizes of the base and the target, each in a single byte, then one instruction that inserts the whole target.
    let mut delta = Vec::new();
    for size in [base.len(), target.len(), target.len()] {
        delta.push(
            u8::try_from(size)
                .ok()
                .filter(|size| *size < 0x80)
                .expect("fits a single byte"),
        );
    }
    delta.extend_from_slice(target);

    let mut pack = gix_pack::data::header::encode(gix_pack::data::Version::V2, 1).to_vec();
    let target_offset = u32::try_from(pack.len())?;
    gix_pack::data::entry::Header::RefDelta { base_id: base_blob_id }.write_to(delta.len() as u64, &mut pack)?;
    let mut compressed = gix_zlib::stream::deflate::Write::new(Vec::new(), gix_zlib::Compression::DEFAULT);
    compressed.write_all(&delta)?;
    compressed.flush()?;
    pack.extend(compressed.into_inner());
    let mut hasher = gix_hash::hasher(object_hash);
    hasher.update(&pack);
    let pack_id = hasher.try_finalize()?;
    pack.extend_from_slice(pack_id.as_slice());
    std::fs::write(pack_dir.join(format!("pack-{pack_id}.pack")), pack)?;

    // A version 1 index: the fan-out table, the offset and id of each object, the pack's hash and its own.
    let mut index = Vec::new();
    for first_byte in 0..=255 {
        index.extend_from_slice(&u32::from(target_blob_id.first_byte() <= first_byte).to_be_bytes());
    }
    index.extend_from_slice(&target_offset.to_be_bytes());
    index.extend_from_slice(target_blob_id.as_slice());
    index.extend_from_slice(pack_id.as_slice());
    let mut hasher = gix_hash::hasher(object_hash);
    hasher.update(&index);
    index.extend_from_slice(hasher.try_finalize()?.as_slice());
    std::fs::write(pack_dir.join(format!("pack-{pack_id}.idx")), index)?;
    Ok(target_blob_id)
}
