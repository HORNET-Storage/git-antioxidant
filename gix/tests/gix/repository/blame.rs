use gix::bstr::BString;
use gix_testtools::TestResult;
use std::num::NonZero;

#[test]
fn stops_at_the_shallow_boundary() -> TestResult {
    let (repo, _tmp) = crate::repo_rw("make_blame_repo.sh")?;
    let head = repo.head_id()?.detach();
    let parent = repo
        .find_commit(head)?
        .parent_ids()
        .next()
        .expect("the fixture's last commit has a parent")
        .detach();
    std::fs::write(repo.git_dir().join("shallow"), format!("{parent}\n"))?;

    let outcome = repo.blame_file("simple.txt".into(), head, Default::default())?;

    let blamed: Vec<_> = outcome
        .entries
        .iter()
        .map(|entry| (entry.commit_id, entry.len.get()))
        .collect();
    assert_eq!(
        blamed,
        [(parent, 3), (head, 1)],
        "the lines older than the shallow commit are blamed on it, as Git blames them"
    );
    Ok(())
}

#[test]
fn simple() -> TestResult {
    let repo = crate::named_repo("make_blame_repo.sh")?;

    let suspect = repo.head_id()?;
    let outcome = repo.blame_file("simple.txt".into(), suspect, Default::default())?;

    assert_eq!(outcome.entries.len(), 4);

    Ok(())
}

#[test]
fn with_options() -> TestResult {
    let repo = crate::named_repo("make_blame_repo.sh")?;

    let options = gix::repository::blame_file::Options {
        ranges: gix::blame::BlameRanges::from_one_based_inclusive_range(1..=2)?,
        ..Default::default()
    };

    let suspect = repo.head_id()?;
    let outcome = repo.blame_file("simple.txt".into(), suspect, options)?;

    assert_eq!(outcome.entries.len(), 2);

    let entries_with_lines: Vec<_> = outcome.entries_with_lines().collect();

    assert!(matches!(
        entries_with_lines.as_slice(),
        &[
            (
                gix::blame::BlameEntry {
                    start_in_blamed_file: 0,
                    start_in_source_file: 0,
                    source_file_name: None,
                    ..
                },
                _,
            ),
            (
                gix::blame::BlameEntry {
                    start_in_blamed_file: 1,
                    start_in_source_file: 1,
                    source_file_name: None,
                    ..
                },
                _,
            )
        ]
    ));

    assert_eq!(entries_with_lines[0].0.len, NonZero::new(1).unwrap());
    assert_eq!(entries_with_lines[1].0.len, NonZero::new(1).unwrap());

    assert_eq!(entries_with_lines[0].1, vec![BString::new("line 1\n".into())]);
    assert_eq!(entries_with_lines[1].1, vec![BString::new("line 2\n".into())]);

    Ok(())
}
