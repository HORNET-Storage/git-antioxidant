pub(crate) type CommitsStorage =
    gix_parallel::OwnShared<gix_fs::SharedFileSnapshotMut<nonempty::NonEmpty<gix_hash::ObjectId>>>;
/// A lazily loaded and auto-updated list of commits which are at the shallow boundary (behind which there are no commits available),
/// sorted to allow bisecting.
pub type Commits = gix_fs::SharedFileSnapshot<nonempty::NonEmpty<gix_hash::ObjectId>>;

/// A repository's objects as walks read them: each commit at the shallow boundary is read without its parents, as Git
/// reads it, so that a walk stops there instead of looking for commits that weren't downloaded.
pub(crate) struct Roots<'repo> {
    repo: &'repo crate::Repository,
    shallow: Option<Commits>,
}

impl<'repo> Roots<'repo> {
    /// The objects of `repo`, with its shallow boundary as it is now.
    pub(crate) fn new(repo: &'repo crate::Repository) -> crate::Result<Self> {
        Ok(Roots {
            repo,
            shallow: repo.shallow_commits()?,
        })
    }

    /// Whether the repository has a shallow boundary.
    pub(crate) fn is_shallow(&self) -> bool {
        self.shallow.is_some()
    }

    fn at_boundary(&self, id: &gix_hash::oid) -> bool {
        self.shallow
            .as_ref()
            .is_some_and(|commits| commits.binary_search(&id.to_owned()).is_ok())
    }
}

impl gix_object::Find for Roots<'_> {
    fn try_find<'a>(&self, id: &gix_hash::oid, buffer: &'a mut Vec<u8>) -> crate::Result<Option<gix_object::Data<'a>>> {
        use crate::error::ResultExt;
        use gix_object::WriteTo;

        if !self.at_boundary(id) {
            return self.repo.objects.try_find(id, buffer);
        }
        let Some(data) = self.repo.objects.try_find(id, buffer)? else {
            return Ok(None);
        };
        let (kind, object_hash) = (data.kind, data.object_hash);
        if kind.is_commit() {
            let mut commit = gix_object::CommitRef::from_bytes(data.data, object_hash)?;
            commit.parents.clear();
            let mut shallow_data = Vec::new();
            commit.write_to(&mut shallow_data).or_error()?;
            drop(commit);
            *buffer = shallow_data;
        }
        Ok(Some(gix_object::Data {
            kind,
            object_hash,
            data: buffer,
        }))
    }

    fn prefetch(&self, ids: &[gix_hash::ObjectId]) -> crate::Result<()> {
        self.repo.objects.prefetch(ids)
    }
}

impl gix_object::FindHeader for Roots<'_> {
    fn try_header(&self, id: &gix_hash::oid) -> crate::Result<Option<gix_object::Header>> {
        use gix_object::Find;

        if !self.at_boundary(id) {
            return self.repo.objects.try_header(id);
        }
        let mut buffer = Vec::new();
        Ok(self.try_find(id, &mut buffer)?.map(|data| gix_object::Header {
            kind: data.kind,
            size: data.data.len() as u64,
        }))
    }
}
