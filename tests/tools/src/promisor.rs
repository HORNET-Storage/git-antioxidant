//! Test support for partial clones: a store that lacks every object at first, and a promisor that fetches them from a
//! complete object directory and records what it was asked for.

use std::{path::PathBuf, sync::Arc};

use gix_error::ResultExt;
use gix_hash::ObjectId;
use gix_object::{Find, Write};
use parking_lot::Mutex;

use crate::Result;

/// A [promisor](gix_odb::Promisor) that copies the objects it's asked for from a complete object directory into the
/// loose objects of the store that lacks them, and records each request.
pub struct CopyObjects {
    /// The object directory that holds every object.
    from: PathBuf,
    /// The object directory of the store that asks for objects.
    to: PathBuf,
    object_hash: gix_hash::Kind,
    requests: Mutex<Vec<Vec<ObjectId>>>,
}

impl CopyObjects {
    /// The ids that each request asked for, in the order of the requests.
    pub fn requests(&self) -> Vec<Vec<ObjectId>> {
        self.requests.lock().clone()
    }
}

impl gix_odb::Promisor for CopyObjects {
    fn fetch(&self, ids: &[ObjectId]) -> gix_error::Result<bool> {
        self.requests.lock().push(ids.to_vec());
        let from = gix_odb::at(&self.from, self.object_hash)
            .or_raise(|| gix_error::message("The complete object directory could not be opened"))?;
        let to = gix_odb::loose::Store::at(&self.to, self.object_hash);
        let mut buf = Vec::new();
        let mut added = false;
        for id in ids {
            if let Some(object) = from.try_find(id, &mut buf)? {
                to.write_buf(object.kind, object.data)?;
                added = true;
            }
        }
        Ok(added)
    }
}

/// Open the object directory `objects_dir`, which is created if needed, as the store of a partial clone that lacks
/// every object at first. Its promisor, which is returned along with it, copies the objects it's asked for from the
/// object directory `complete_objects_dir`.
pub fn store(
    complete_objects_dir: impl Into<PathBuf>,
    objects_dir: impl Into<PathBuf>,
) -> Result<(gix_odb::Handle, Arc<CopyObjects>)> {
    let objects_dir = objects_dir.into();
    std::fs::create_dir_all(&objects_dir)?;
    let object_hash = crate::object_hash();
    let promisor = Arc::new(CopyObjects {
        from: complete_objects_dir.into(),
        to: objects_dir.clone(),
        object_hash,
        requests: Mutex::default(),
    });
    let store = gix_odb::at_opts(
        objects_dir,
        object_hash,
        [],
        gix_odb::store::init::Options {
            promisor: Some(promisor.clone() as Arc<dyn gix_odb::Promisor>),
            ..Default::default()
        },
    )?;
    Ok((store, promisor))
}
