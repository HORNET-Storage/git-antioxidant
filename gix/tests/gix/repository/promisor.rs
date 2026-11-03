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

#[test]
fn objects_missing_from_the_object_database_are_fetched() -> TestResult {
    let source = tempfile::tempdir()?;
    let blob_id = empty_bare_repo(source.path())?
        .write_blob(b"fetched when needed")?
        .detach();
    let target = tempfile::tempdir()?;
    empty_bare_repo(target.path())?;

    let promisor = Arc::new(CopyLooseObjects {
        from: source.path().join("objects"),
        to: target.path().join("objects"),
        requests: Mutex::default(),
    });
    let repo = gix::open_opts(target.path(), gix::open::Options::isolated().promisor(promisor.clone()))?;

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
