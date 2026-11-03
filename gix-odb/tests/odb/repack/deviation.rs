//! Where [`gix_odb::repack::repack()`] deviates from git, as the module's documentation describes.

use std::collections::BTreeSet;

use gix_odb::repack::{Options, Survey};
use gix_testtools::TestResult;

use super::{Case, file_name, repack};

#[test]
fn no_promisor_pack_without_objects_is_written() -> TestResult {
    let case = Case::writable("promisors")?;
    let survey = Survey::at(&case.objects_dir(), gix_testtools::object_hash())?;
    let geometric: Vec<_> = survey.geometric().collect();
    let [other] = geometric.as_slice() else {
        return Err("the case has one pack that isn't a promisor pack".into());
    };
    // Then the kept pack holds the blobs of both promisor packs, and git writes a promisor pack without objects.
    std::fs::write(other.index_path.with_extension("keep"), b"")?;
    let objects_before = case.objects()?;

    let outcome = case.repack(Options::default())?;

    assert_eq!(case.objects()?, objects_before, "every object remains");
    case.git(["fsck", "--full", "--no-dangling"])?;
    assert_eq!(
        (outcome.pack, outcome.promisor_pack),
        (None, None),
        "no pack was written"
    );
    let promisor_packs: Vec<_> = survey.promisors().map(|pack| pack.index_path.clone()).collect();
    assert_eq!(promisor_packs.len(), 2, "the case has two promisor packs");
    assert_eq!(
        outcome.removed_packs, promisor_packs,
        "the promisor packs were combined and removed nevertheless, as git removes them"
    );
    assert_eq!(
        case.packs()?,
        BTreeSet::from([file_name(&other.index_path)?]),
        "only the kept pack remains"
    );
    Ok(())
}

#[test]
fn an_incremental_multi_pack_index_is_removed_whenever_packs_are() -> TestResult {
    let repacked = repack("midx-incremental")?;
    repacked.assert_packs_and_objects_as_git()?;
    let case = &repacked.case;
    assert!(
        case.record("midx-after")?
            .iter()
            .any(|path| path == "multi-pack-index.d/multi-pack-index-chain"),
        "git kept the chain, as it lists only the pack that remains"
    );
    assert_eq!(
        case.multi_pack_indices()?,
        Vec::<String>::new(),
        "here, the chain and its layers were removed"
    );
    assert!(
        case.pack_dir().join("multi-pack-index.d").is_dir(),
        "the directory of the chain remains"
    );
    Ok(())
}

#[test]
fn fanout_directories_remain_when_their_loose_objects_are_removed() -> TestResult {
    let repacked = repack("loose-only")?;
    let case = &repacked.case;
    assert_eq!(case.loose()?, Vec::<String>::new(), "every loose object was removed");
    for name in &repacked.loose_before {
        let fanout = case.objects_dir().join(&name[..2]);
        assert!(fanout.is_dir(), "{} remains", fanout.display());
    }
    Ok(())
}
