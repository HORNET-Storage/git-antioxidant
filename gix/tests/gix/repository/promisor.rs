//! A repository opened with a promisor asks it for objects that its object database doesn't hold.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use gix::error::{ResultExt, message};
use gix_testtools::{Result, TestResult, tempfile};

/// A promisor that copies the loose objects it's asked for from another object database, and records what it's
/// asked for.
struct CopyLooseObjects {
    from: PathBuf,
    to: PathBuf,
    requests: Mutex<Vec<Vec<gix::ObjectId>>>,
}

impl CopyLooseObjects {
    fn requests(&self) -> Vec<Vec<gix::ObjectId>> {
        self.requests
            .lock()
            .expect("no test panicked while holding the lock")
            .clone()
    }
}

impl gix::odb::Promisor for CopyLooseObjects {
    fn fetch(&self, ids: &[gix::ObjectId]) -> gix::Result<bool> {
        self.requests
            .lock()
            .expect("no test panicked while holding the lock")
            .push(ids.to_vec());
        let mut added = false;
        for id in ids {
            let hex = id.to_string();
            let (fan_out_dir, file_name) = hex.split_at(2);
            let source = self.from.join(fan_out_dir).join(file_name);
            if source.is_file() {
                let target_dir = self.to.join(fan_out_dir);
                std::fs::create_dir_all(&target_dir).or_raise(|| message("Could not create a fan-out directory"))?;
                std::fs::copy(&source, target_dir.join(file_name)).or_raise(|| message("Could not copy an object"))?;
                added = true;
            }
        }
        Ok(added)
    }
}

fn empty_bare_repo(path: &Path) -> Result<gix::Repository> {
    Ok(gix::ThreadSafeRepository::init_opts(
        path,
        gix::create::Kind::Bare,
        gix::create::Options {
            object_hash: Some(gix_testtools::object_hash()),
            ..Default::default()
        },
        gix::open::Options::isolated(),
    )?
    .into())
}

/// Open the repository at `target` with a promisor that copies the objects it's asked for from the repository at
/// `source`.
fn open_with_promisor(source: &Path, target: &Path) -> Result<(gix::Repository, Arc<CopyLooseObjects>)> {
    let promisor = Arc::new(CopyLooseObjects {
        from: source.join("objects"),
        to: target.join("objects"),
        requests: Mutex::default(),
    });
    let repo = gix::open_opts(target, gix::open::Options::isolated().promisor(promisor.clone()))?;
    Ok((repo, promisor))
}

#[test]
fn objects_missing_from_the_object_database_are_fetched() -> TestResult {
    let source = tempfile::tempdir()?;
    let blob_id = empty_bare_repo(source.path())?
        .write_blob(b"fetched when needed")?
        .detach();
    let target = tempfile::tempdir()?;
    empty_bare_repo(target.path())?;
    let (repo, promisor) = open_with_promisor(source.path(), target.path())?;

    assert!(
        !repo.has_object(blob_id),
        "checking whether an object exists doesn't fetch it"
    );
    assert!(promisor.requests().is_empty(), "so the promisor wasn't asked yet");

    assert_eq!(
        repo.find_blob(blob_id)?.data,
        b"fetched when needed",
        "the object the promisor added is read"
    );
    assert_eq!(
        promisor.requests(),
        [vec![blob_id]],
        "the repository asked for the missing object alone"
    );
    Ok(())
}

#[test]
fn prefetched_objects_are_fetched_in_one_request() -> TestResult {
    let source = tempfile::tempdir()?;
    let source_repo = empty_bare_repo(source.path())?;
    let first_blob_id = source_repo.write_blob(b"first")?.detach();
    let second_blob_id = source_repo.write_blob(b"second")?.detach();
    let target = tempfile::tempdir()?;
    empty_bare_repo(target.path())?;
    let (repo, promisor) = open_with_promisor(source.path(), target.path())?;

    let empty_tree_id = gix::ObjectId::empty_tree(repo.object_hash());
    gix::objs::Find::prefetch(&repo, &[first_blob_id, empty_tree_id, second_blob_id])?;
    assert_eq!(
        promisor.requests(),
        [vec![first_blob_id, second_blob_id]],
        "one request for both objects, without the empty tree, which is found without being stored"
    );

    assert_eq!(repo.find_blob(first_blob_id)?.data, b"first");
    assert_eq!(repo.find_blob(second_blob_id)?.data, b"second");
    assert_eq!(
        promisor.requests().len(),
        1,
        "the prefetched objects are read without asking again"
    );
    Ok(())
}

#[test]
#[cfg(feature = "blame")]
fn without_an_index_blames_and_diffs_fetch_only_the_trees_of_head_on_their_paths() -> TestResult {
    use gix::objs::tree::EntryKind;

    let source = tempfile::tempdir()?;
    let source_repo = empty_bare_repo(source.path())?;
    let attributes = source_repo.write_blob("*.txt -diff\n")?.detach();
    let mut editor = source_repo.edit_tree(gix::ObjectId::empty_tree(source_repo.object_hash()))?;
    editor.upsert(".gitattributes", EntryKind::Blob, attributes)?;
    editor.upsert(
        "changed/file.txt",
        EntryKind::Blob,
        source_repo.write_blob("one\n")?.detach(),
    )?;
    editor.upsert(
        "unchanged/file.txt",
        EntryKind::Blob,
        source_repo.write_blob("same\n")?.detach(),
    )?;
    let first_tree = editor.write()?.detach();
    editor.upsert(
        "changed/file.txt",
        EntryKind::Blob,
        source_repo.write_blob("one\ntwo\n")?.detach(),
    )?;
    let second_tree = editor.write()?.detach();
    let unchanged_tree = source_repo
        .find_tree(second_tree)?
        .find_entry("unchanged")
        .expect("the tree has this folder")
        .object_id();
    let signature = gix::actor::Signature {
        name: "a".into(),
        email: "a@example.com".into(),
        time: gix_date::parse_header("1 +0000").expect("a valid time"),
    };
    let mut time = gix_date::parse::TimeBuf::default();
    let signature = signature.to_ref(&mut time);
    let first = source_repo
        .new_commit_as(signature, signature, "first", first_tree, gix::commit::NO_PARENT_IDS)?
        .id;
    let second = source_repo
        .new_commit_as(signature, signature, "second", second_tree, [first])?
        .id;

    let target = tempfile::tempdir()?;
    empty_bare_repo(target.path())?;
    std::fs::write(target.path().join("HEAD"), format!("{second}\n"))?;
    let (repo, promisor) = open_with_promisor(source.path(), target.path())?;

    let blamed: Vec<_> = repo
        .blame_file("changed/file.txt".into(), second, Default::default())?
        .entries
        .iter()
        .map(|entry| (entry.commit_id, entry.len.get()))
        .collect();
    assert_eq!(
        blamed,
        [(first, 1), (second, 1)],
        "each line is blamed on the commit that added it"
    );

    let mut changed = Vec::new();
    let mut cache = repo.diff_resource_cache_for_tree_diff()?;
    repo.find_tree(first_tree)?
        .changes()?
        .for_each_to_obtain_tree(&repo.find_tree(second_tree)?, |change| {
            if !change.entry_mode().is_tree() {
                let is_binary = change.diff(&mut cache)?.line_counts()?.is_none();
                changed.push((change.location().to_owned(), is_binary));
            }
            Ok(std::ops::ControlFlow::Continue(()))
        })?;
    assert_eq!(
        changed,
        [(gix::bstr::BString::from("changed/file.txt"), true)],
        "the file is binary to diffs, as the `.gitattributes` file in the tree of `HEAD` says"
    );

    let fetched = promisor.requests().concat();
    assert!(
        fetched.contains(&attributes),
        "which was fetched to read the attributes"
    );
    assert!(
        !fetched.contains(&unchanged_tree),
        "but the tree of `unchanged`, which no path of the blame or the diff is in, wasn't fetched to find them"
    );
    Ok(())
}
