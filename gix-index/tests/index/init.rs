use gix_testtools::TestResult;
use std::path::Path;

use crate::{odb_at, scripted_fixture_read_only};
use gix_index::State;

#[test]
fn from_tree() -> gix_testtools::TestResult {
    let fixtures = [
        "make_index/v2.sh",
        "make_index/v2_more_files.sh",
        "make_index/v2_all_file_kinds.sh",
        "make_index/v4_more_files_IEOT.sh",
    ];

    for fixture in fixtures {
        let worktree_dir = scripted_fixture_read_only(fixture)?;

        let tree_id = tree_id(&worktree_dir);

        let git_dir = worktree_dir.join(".git");
        let expected_state = gix_index::File::at(
            git_dir.join("index"),
            gix_testtools::object_hash(),
            false,
            Default::default(),
        )?;
        let odb = odb_at(git_dir.join("objects"))?;
        let actual_state = State::from_tree(&tree_id, &odb, Default::default())?;

        compare_states(&actual_state, &expected_state, fixture);
    }
    Ok(())
}

#[test]
fn from_tree_validation() -> TestResult {
    let mut error_snapshots = Vec::new();
    use gix_index::validate::path::component::Error;

    let root = scripted_fixture_read_only("make_traverse_literal_separators.sh")?;
    for repo_name in [
        "traverse_dotdot_slashes",
        "traverse_dotgit_slashes",
        "traverse_dotgit_backslashes",
        "traverse_dotdot_backslashes",
    ] {
        let worktree_dir = root.join(repo_name);
        let tree_id = tree_id(&worktree_dir);
        let git_dir = worktree_dir.join(".git");
        let odb = odb_at(git_dir.join("objects"))?;

        let err = State::from_tree(&tree_id, &odb, Default::default())
            .expect_err("tree entries with path separators must fail validation");
        error_snapshots.push(gix_testtools::redact_debug_snapshot(&(err), &[]));
        assert!(err.is_validation(), "invalid path components are validation errors");
        assert!(
            matches!(err.downcast_any_ref::<Error>(), Some(Error::PathSeparator)),
            "the concrete path-separator violation remains available beneath the index context"
        );
        assert!(
            matches!(err.probable_cause().downcast_ref::<Error>(), Some(Error::PathSeparator)),
            "conversion selects the concrete path violation rather than its classification marker"
        );
    }
    insta::assert_debug_snapshot!(error_snapshots, "from tree validation", @r#"
    [
        The path "../outside" is invalid
        
        Caused by:
            0: Path separators like / or \ are not allowed,
        The path ".git/hooks/pre-commit" is invalid
        
        Caused by:
            0: Path separators like / or \ are not allowed,
        The path ".git\hooks\pre-commit" is invalid
        
        Caused by:
            0: Path separators like / or \ are not allowed,
        The path "..\outside" is invalid
        
        Caused by:
            0: Path separators like / or \ are not allowed,
    ]
    "#);
    Ok(())
}

/// As Git's `verify_path()` does, the checks of a symbolic link apply to each component of its path, so a link in a
/// directory named `.gitmodules` is refused, and a file there isn't.
#[test]
fn from_tree_refuses_symlinks_in_directories_named_like_gitmodules() -> TestResult {
    use gix_index::validate::path::component::Error;
    use gix_object::{Write, tree::EntryKind};

    let worktree_dir = scripted_fixture_read_only("make_index/v2.sh")?;
    let odb = odb_at(worktree_dir.join(".git").join("objects"))?;
    let objects = gix_odb::memory::Proxy::new(odb, gix_testtools::object_hash());
    let blob = objects.write_buf(gix_object::Kind::Blob, b"target")?;
    let tree_with = |kind: EntryKind| -> gix_testtools::Result<gix_hash::ObjectId> {
        let entry = |kind: EntryKind, filename: &str, oid| gix_object::tree::Entry {
            mode: kind.into(),
            filename: filename.into(),
            oid,
        };
        let directory = objects.write(&gix_object::Tree {
            entries: vec![entry(kind, "name", blob)],
        })?;
        Ok(objects.write(&gix_object::Tree {
            entries: vec![entry(EntryKind::Tree, ".gitmodules", directory)],
        })?)
    };

    let err = State::from_tree(&tree_with(EntryKind::Link)?, &objects, Default::default())
        .expect_err("a link below a directory named .gitmodules is refused");
    assert_eq!(err.to_string(), r#"The path ".gitmodules/name" is invalid"#);
    assert!(
        matches!(err.downcast_any_ref::<Error>(), Some(Error::SymlinkedGitModules)),
        "the directory of the link is checked as the link would be"
    );
    State::from_tree(&tree_with(EntryKind::Blob)?, &objects, Default::default())?;
    Ok(())
}

#[test]
fn from_tree_returns_file_directory_conflicts_until_fixed() -> gix_testtools::TestResult {
    let worktree_dir = scripted_fixture_read_only("make_symlink_prefix_reuse_advisory.sh")?;
    let tree_id = tree_id(&worktree_dir);
    let odb = odb_at(worktree_dir.join(".git").join("objects"))?;

    let actual_state = State::from_tree(&tree_id, &odb, Default::default())?;
    actual_state.verify_entries()?;

    let paths: Vec<_> = actual_state
        .entries()
        .iter()
        .map(|entry| entry.path(&actual_state).to_owned())
        .collect();
    assert_eq!(
        paths,
        ["a", "a/post-checkout", "payload"],
        "from_tree currently returns malformed file/directory conflicts; update this expected unfixed state once fixed"
    );
    Ok(())
}

#[test]
fn from_tree_stops_at_trees_below_the_limit() -> gix_testtools::TestResult {
    let worktree_dir = scripted_fixture_read_only("make_index/v2_more_files.sh")?;
    let tree_id = tree_id(&worktree_dir);
    let odb = odb_at(worktree_dir.join(".git").join("objects"))?;
    let from_tree = |max_tree_depth| {
        let options = gix_index::init::from_tree::Options {
            max_tree_depth,
            ..Default::default()
        };
        State::from_tree(&tree_id, &odb, options)
    };

    from_tree(1)?;
    let err = from_tree(0).expect_err("the tree `d` has the depth 1");
    assert_eq!(err.to_string(), "exceeded maximum allowed tree depth");
    Ok(())
}

/// A store that lacks the trees, as that of a partial clone does, is asked for the root tree as it's read, and then for
/// all trees of each level in one request, and the index is the same as Git's.
#[test]
fn from_tree_fetches_missing_trees_a_level_at_a_time() -> TestResult {
    let fixture = "make_index/v2_deeper_tree.sh";
    let git_dir = scripted_fixture_read_only(fixture)?.join(".git");
    let expected_state = gix_index::File::at(
        git_dir.join("index"),
        gix_testtools::object_hash(),
        false,
        Default::default(),
    )?;
    let tree_id = expected_state
        .tree()
        .filter(|tree| tree.num_entries.is_some())
        .expect("`git commit` leaves a valid cache tree, whose root is the committed tree")
        .id;
    let objects_dir = gix_testtools::tempfile::tempdir()?;
    let (odb, promisor) = gix_testtools::promisor::store(git_dir.join("objects"), objects_dir.path())?;

    let actual_state = State::from_tree(&tree_id, &odb, Default::default())?;

    compare_states(&actual_state, &expected_state, fixture);
    let request_sizes: Vec<_> = promisor.requests().iter().map(Vec::len).collect();
    assert_eq!(
        request_sizes,
        [1, 2, 3, 1],
        "the root, then `d` and `sub`, then `d/nested`, `sub/b` and `sub/c` but not `sub/a`, which is the same tree as \
         `d/nested`, and last `sub/c/d`"
    );
    Ok(())
}

#[test]
fn new() {
    let state = State::new(gix_hash::Kind::Sha1);
    assert_eq!(state.entries().len(), 0);
    assert_eq!(state.version(), gix_index::Version::V2);
    assert_eq!(state.object_hash(), gix_hash::Kind::Sha1);
}

fn compare_states(actual: &State, expected: &State, fixture: &str) {
    actual.verify_entries().expect("valid");
    actual.verify_extensions(false, gix_object::find::Never).expect("valid");

    assert_eq!(
        actual.entries().len(),
        expected.entries().len(),
        "entry count mismatch in {fixture:?}",
    );

    for (a, e) in actual.entries().iter().zip(expected.entries()) {
        assert_eq!(a.id, e.id, "entry id mismatch in {fixture:?}");
        assert_eq!(a.flags, e.flags, "entry flags mismatch in {fixture:?}");
        assert_eq!(a.mode, e.mode, "entry mode mismatch in {fixture:?}");
        assert_eq!(a.path(actual), e.path(expected), "entry path mismatch in {fixture:?}");
    }
}

fn tree_id(root: &Path) -> gix_hash::ObjectId {
    let hex_hash =
        std::fs::read_to_string(root.join("head.tree")).expect("head.tree was created by git rev-parse @^{tree}");
    hex_hash.trim().parse().expect("valid hash")
}
