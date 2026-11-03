/// Supplies objects that a partial clone left out, as Git's promisor remotes do.
///
/// A [`Store`](crate::Store) that has a promisor asks it for an object that none of its object directories hold,
/// after reading them again, and then looks for the object once more. It never asks for objects whose existence is
/// merely checked, as with [`Exists`](gix_object::Exists), nor for objects named by an abbreviated id. Handles whose
/// [`fetch_missing`](crate::store::Handle::fetch_missing) is off never ask either.
///
/// The promisor is called on the thread of the lookup, while the handle that looks the object up is busy, so it must
/// not read objects through that handle. It may open a handle of its own on the same store, with `fetch_missing`
/// turned off.
pub trait Promisor: Send + Sync {
    /// Put the objects named by `ids` into one of the store's object directories, as packs or as loose objects,
    /// and return `true` if any of them were added.
    ///
    /// Objects it can't or won't supply stay missing, and so does every object if it returns `false`.
    /// An error is passed on to whoever looked the object up, so that a failed fetch isn't mistaken for a missing
    /// object.
    fn fetch(&self, ids: &[gix_hash::ObjectId]) -> gix_error::Result<bool>;

    /// Return the kind and size of the missing object `id`, if they can be known without fetching it.
    ///
    /// [Header lookups](gix_object::FindHeader) ask for this before fetching the object. The default knows nothing,
    /// so the object is fetched instead.
    fn header_of_missing(&self, id: &gix_hash::oid) -> gix_error::Result<Option<gix_object::Header>> {
        let _ = id;
        Ok(None)
    }
}
