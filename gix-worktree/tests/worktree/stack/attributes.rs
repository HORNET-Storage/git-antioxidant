use std::path::Path;

use bstr::ByteSlice;
use gix_attributes::search::Outcome;
use gix_glob::pattern::Case;
use gix_hash::ObjectId;
use gix_object::FindExt;
use gix_testtools::TestResult;
use gix_worktree::stack::state;

use crate::stack::probe_case;

#[test]
fn baseline() -> TestResult {
    // Due to the way our setup differs from gits dynamic stack (which involves trying to read files from disk
    // by path) we can only test one case baseline, so we require multiple platforms (or filesystems) to run this.
    let case = probe_case()?;
    let dir = crate::scripted_fixture_read_only("make_attributes_baseline.sh")?;
    let base = dir.join("basics");
    let git_dir = base.join(".git");

    let mut buf = Vec::new();
    let mut collection = gix_attributes::search::MetadataCollection::default();
    let state = gix_worktree::stack::State::for_checkout(
        false,
        gix_worktree::validate::path::component::Options {
            protect_windows: false,
            protect_ntfs: false,
            ..Default::default()
        },
        state::Attributes::new(
            gix_attributes::Search::new_globals([base.join("user.attributes")], &mut buf, &mut collection)?,
            Some(git_dir.join("info").join("attributes")),
            gix_worktree::stack::state::attributes::Source::WorktreeThenIdMapping,
            collection,
        ),
    );

    let mut cache = gix_worktree::Stack::new(&base, state, case, buf, vec![]);

    let mut actual = cache.attribute_matches();
    let input = std::fs::read(base.join("baseline"))?;
    for (rela_path, expected) in (baseline::Expectations { lines: input.lines() }) {
        let entry = cache.at_entry(rela_path, None, &gix_object::find::Never)?;
        let has_match = entry.matching_attributes(&mut actual);

        assert_eq!(
            has_match,
            !expected.is_empty(),
            "matches are reported when git reports them, too"
        );
        assert_references(&actual);
        assert_eq!(actual.iter_selected().count(), 0, "no selection made yet");
        let actual: Vec<_> = actual
            .iter()
            .filter_map(|m| (!m.assignment.state.is_unspecified()).then_some(m.assignment))
            .collect();
        assert_eq!(actual, expected, "we have the same matches: {rela_path:?}");
        assert_eq!(has_match, !actual.is_empty());
    }

    let mut actual = cache.selected_attribute_matches(["info", "test"]);
    let input = std::fs::read(base.join("baseline.selected"))?;
    for (rela_path, expected) in (baseline::Expectations { lines: input.lines() }) {
        let entry = cache.at_entry(rela_path, None, &gix_object::find::Never)?;
        let has_match = entry.matching_attributes(&mut actual);

        assert_eq!(
            has_match,
            !expected.is_empty(),
            "matches are reported when git reports them, too"
        );
        assert_references(&actual);
        let actual: Vec<_> = actual.iter_selected().map(|m| m.assignment).collect();
        assert_eq!(actual, expected, "we have the same matches: {rela_path:?}");
        assert_eq!(has_match, !actual.is_empty());
    }

    Ok(())
}

#[test]
fn a_tree_source_reads_attributes_as_git_does_from_that_tree() -> TestResult {
    let base = crate::scripted_fixture_read_only("make_attributes_baseline.sh")?.join("basics");
    let objects = gix_odb::at(base.join(".git").join("objects"), gix_testtools::object_hash())?;
    let mut cache = head_tree_stack(&base, probe_case()?)?;

    let mut actual = cache.attribute_matches();
    let input = std::fs::read(base.join("baseline.tree"))?;
    for (rela_path, expected) in (baseline::Expectations { lines: input.lines() }) {
        let entry = cache.at_entry(rela_path, None, &objects)?;
        let has_match = entry.matching_attributes(&mut actual);

        assert_eq!(
            has_match,
            !expected.is_empty(),
            "matches are reported when git reports them, too"
        );
        let actual: Vec<_> = actual
            .iter()
            .filter_map(|m| (!m.assignment.state.is_unspecified()).then_some(m.assignment))
            .collect();
        assert_eq!(actual, expected, "we have the same matches: {rela_path:?}");
    }
    Ok(())
}

#[test]
fn a_tree_source_reads_only_the_trees_on_the_paths_it_looks_up() -> TestResult {
    let base = crate::scripted_fixture_read_only("make_attributes_baseline.sh")?.join("basics");
    let complete_objects = base.join(".git").join("objects");
    let tmp = gix_testtools::tempfile::tempdir()?;
    let (objects, promisor) = gix_testtools::promisor::store(&complete_objects, tmp.path().join("objects"))?;
    let mut cache = head_tree_stack(&base, Case::Sensitive)?;

    let mut matches = cache.attribute_matches();
    assert!(
        cache.at_entry("a/g", None, &objects)?.matching_attributes(&mut matches),
        "the attributes of `a/.gitattributes` apply"
    );

    let complete = gix_odb::at(complete_objects, gix_testtools::object_hash())?;
    let mut buf = Vec::new();
    let mut entry = |tree: &ObjectId, name: &str, is_dir: bool| -> crate::Result<ObjectId> {
        Ok(complete
            .find_tree(tree, &mut buf)?
            .bisect_entry(name.into(), is_dir)
            .expect("the fixture has this entry")
            .oid
            .to_owned())
    };
    let root = head_tree(&base)?;
    let a = entry(&root, "a", true)?;
    assert_eq!(
        promisor.requests(),
        [
            vec![root],
            vec![entry(&root, ".gitattributes", false)?],
            vec![a],
            vec![entry(&a, ".gitattributes", false)?],
        ],
        "the trees of the root and of `a` are read with their `.gitattributes` files, but not the tree of `a/b`"
    );
    Ok(())
}

/// A stack that reads the `.gitattributes` files of the tree of `HEAD` in the fixture at `base`, along with the global
/// attributes and those of `.git/info/attributes`, which Git reads as well, and with a worktree that doesn't exist.
fn head_tree_stack(base: &Path, case: Case) -> crate::Result<gix_worktree::Stack> {
    let mut buf = Vec::new();
    let mut collection = gix_attributes::search::MetadataCollection::default();
    let attributes = state::Attributes::new(
        gix_attributes::Search::new_globals([base.join("user.attributes")], &mut buf, &mut collection)?,
        Some(base.join(".git").join("info").join("attributes")),
        state::attributes::Source::Tree(head_tree(base)?),
        collection,
    );
    Ok(gix_worktree::Stack::new(
        base.join("does-not-exist"),
        gix_worktree::stack::State::AttributesStack(attributes),
        case,
        buf,
        Vec::new(),
    ))
}

/// The id of the tree of `HEAD` in the fixture at `base`.
fn head_tree(base: &Path) -> crate::Result<ObjectId> {
    Ok(ObjectId::from_hex(std::fs::read(base.join("head-tree.hex"))?.trim())?)
}

fn assert_references(out: &Outcome) {
    for m in out.iter() {
        if let Some(source) = m.kind.source_id() {
            let sm = out
                .match_by_id(source)
                .expect("sources are always available in the outcome");
            assert_ne!(
                sm.assignment.name, m.assignment.name,
                "it's impossible to resolve to ourselves"
            );
        }
    }
}

mod baseline {
    use bstr::{BStr, ByteSlice};
    use gix_attributes::{AssignmentRef, StateRef};

    pub struct Expectations<'a> {
        pub lines: bstr::Lines<'a>,
    }

    impl<'a> Iterator for Expectations<'a> {
        type Item = (
            &'a BStr,
            // Names might refer to attributes or macros
            Vec<AssignmentRef<'a>>,
        );

        fn next(&mut self) -> Option<Self::Item> {
            let path = self.lines.next()?;
            let mut assignments = Vec::new();
            loop {
                let line = self.lines.next()?;
                if line.is_empty() {
                    return Some((path.as_bstr(), assignments));
                }

                let mut prev = None;
                let mut tokens = line.splitn(3, |b| {
                    let is_match = *b == b' ' && prev.take() == Some(b':');
                    prev = Some(*b);
                    is_match
                });

                if let Some(((_path, attr), info)) = tokens.next().zip(tokens.next()).zip(tokens.next()) {
                    let state = match info {
                        b"set" => StateRef::Set,
                        b"unset" => StateRef::Unset,
                        b"unspecified" => StateRef::Unspecified,
                        _ => StateRef::from_bytes(info),
                    };
                    let attr = attr.trim_end_with(|b| b == ':');
                    assignments.push(AssignmentRef {
                        name: gix_attributes::NameRef::try_from(attr.as_bstr()).expect("valid attributes"),
                        state,
                    });
                } else {
                    unreachable!("invalid line format: {line:?}", line = line.as_bstr())
                }
            }
        }
    }
}
