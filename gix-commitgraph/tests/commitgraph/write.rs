use std::{collections::HashMap, path::Path};

use gix_commitgraph::write::{Commit, Options, Outcome, split};
use gix_hash::ObjectId;

/// Two copies of the same repository: `ours` gets its commit-graph from `split()`, `theirs` from Git.
struct Repos<'a> {
    ours: &'a Path,
    theirs: &'a Path,
}

impl Repos<'_> {
    /// Run Git with `arguments` in both repositories, which do the same.
    fn both(&self, arguments: &str) -> gix_testtools::Result<String> {
        let output = gix_testtools::git(self.ours, arguments)?;
        assert_eq!(
            gix_testtools::git(self.theirs, arguments)?,
            output,
            "both repositories stay the same: {arguments}"
        );
        Ok(output)
    }

    /// Make `count` commits in both repositories, named after `step`.
    fn commit(&self, step: &str, count: usize) -> gix_testtools::Result {
        for n in 1..=count {
            self.both(&format!("commit -q --allow-empty -m {step}-{n}"))?;
        }
        Ok(())
    }

    /// Write the commit-graph of `ours` with `split()` and `options`, and that of `theirs` with
    /// `git commit-graph write --reachable --split` and `git_options`, then require the same files.
    fn write(&self, step: &str, options: Options, git_options: &[&str]) -> gix_testtools::Result<Outcome> {
        let outcome = write_ours(self.ours, options)?;
        let status = gix_testtools::git_command(self.theirs)
            .args(["commit-graph", "write", "--reachable", "--split", "--no-progress"])
            .args(git_options)
            .status()?;
        assert!(status.success(), "Git writes the commit-graph: {step}");
        self.same(step)?;
        Ok(outcome)
    }

    /// Require the commit-graph files of both repositories to be the same.
    fn same(&self, step: &str) -> gix_testtools::Result {
        let (ours, theirs) = (graph_files(self.ours)?, graph_files(self.theirs)?);
        let names = |files: &[GraphFile]| {
            files
                .iter()
                .map(|file| (file.name.clone(), file.read_only))
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&ours), names(&theirs), "the same files, read-only alike: {step}");
        for (ours, theirs) in ours.iter().zip(&theirs) {
            assert!(ours.data == theirs.data, "{} has the same bytes: {step}", ours.name);
        }
        Ok(())
    }
}

struct GraphFile {
    name: String,
    read_only: bool,
    data: Vec<u8>,
}

/// `info/commit-graph` and the files in `info/commit-graphs/` of `repo`, by name.
fn graph_files(repo: &Path) -> gix_testtools::Result<Vec<GraphFile>> {
    let info = repo.join(".git").join("objects").join("info");
    let mut paths = vec![("commit-graph".to_owned(), info.join("commit-graph"))];
    if let Ok(entries) = std::fs::read_dir(info.join("commit-graphs")) {
        for entry in entries {
            let entry = entry?;
            paths.push((
                format!("commit-graphs/{}", entry.file_name().to_string_lossy()),
                entry.path(),
            ));
        }
    }
    let mut files = Vec::new();
    for (name, path) in paths {
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        files.push(GraphFile {
            name,
            read_only: metadata.permissions().readonly(),
            data: std::fs::read(&path)?,
        });
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(files)
}

/// Write the commit-graph of `repo` with `split()`, starting from its refs as `--reachable` does.
fn write_ours(repo: &Path, options: Options) -> gix_testtools::Result<Outcome> {
    let object_hash = gix_testtools::object_hash();
    let commits = commits(repo)?;
    // Each ref's object, peeled, if it's a commit.
    let mut tips = Vec::new();
    for line in gix_testtools::git(repo, "for-each-ref --format='%(*objectname) %(objectname)'")?.lines() {
        let id = ObjectId::from_hex(
            line.split_whitespace()
                .next()
                .expect("every ref names an object")
                .as_bytes(),
        )?;
        if commits.contains_key(&id) {
            tips.push(id);
        }
    }
    Ok(split(
        &repo.join(".git").join("objects"),
        tips,
        object_hash,
        |id| Ok(commits.get(id).and_then(|data| Commit::from_bytes(data, object_hash))),
        options,
    )?)
}

/// The commits of `repo` by ID, with the body of each object.
fn commits(repo: &Path) -> gix_testtools::Result<HashMap<ObjectId, Vec<u8>>> {
    let output = gix_testtools::git_command(repo)
        .args(["cat-file", "--batch-all-objects", "--batch"])
        .output()?;
    assert!(output.status.success(), "Git lists the objects");
    let mut commits = HashMap::new();
    let mut rest = output.stdout.as_slice();
    while !rest.is_empty() {
        let end = rest
            .iter()
            .position(|byte| *byte == b'\n')
            .expect("each object has a header line");
        let header = std::str::from_utf8(&rest[..end])?;
        let mut fields = header.split(' ');
        let (Some(id), Some(kind), Some(size)) = (fields.next(), fields.next(), fields.next()) else {
            panic!("a header has an ID, a kind and a size: {header}");
        };
        let size: usize = size.parse()?;
        if kind == "commit" {
            commits.insert(ObjectId::from_hex(id.as_bytes())?, rest[end + 1..][..size].to_vec());
        }
        rest = &rest[end + 1 + size + 1..];
    }
    Ok(commits)
}

/// The number of commits in the new layer and of layers in the chain.
fn counts(outcome: Outcome) -> Option<(u32, u32)> {
    match outcome {
        Outcome::Unchanged => None,
        Outcome::Written {
            num_commits,
            num_layers,
            ..
        } => Some((num_commits, num_layers)),
    }
}

/// Remove a file that Git may have made read-only, which Windows doesn't remove otherwise.
fn remove(path: &Path) -> std::io::Result<()> {
    let mut permissions = std::fs::metadata(path)?.permissions();
    #[allow(
        clippy::permissions_set_readonly_false,
        reason = "the file is removed right after, and only Windows needs this"
    )]
    permissions.set_readonly(false);
    std::fs::set_permissions(path, permissions)?;
    std::fs::remove_file(path)
}

#[test]
fn split_writes_the_files_git_writes() -> gix_testtools::Result {
    let ours = gix_testtools::scripted_fixture_writable("write_split.sh")?;
    let theirs = gix_testtools::scripted_fixture_writable("write_split.sh")?;
    let repos = Repos {
        ours: ours.path(),
        theirs: theirs.path(),
    };
    let defaults = Options::default();
    let graphs = |repo: &Path| repo.join(".git").join("objects").join("info").join("commit-graphs");

    let outcome = repos.write("without a graph, every commit", defaults, &[])?;
    assert_eq!(counts(outcome), Some((9, 1)), "the first layer holds every commit");

    let octopus =
        repos.both("commit-tree -m octopus-2 -p main -p octopus -p side -p annotated^{commit} main^{tree}")?;
    repos.both(&format!("update-ref refs/heads/octopus-2 {}", octopus.trim()))?;
    let outcome = repos.write("an octopus merge whose parents are in the layer below", defaults, &[])?;
    assert_eq!(counts(outcome), Some((1, 2)), "nine commits are more than twice one");

    repos.commit("merged", 2)?;
    let outcome = repos.write("two commits on a layer of one", defaults, &[])?;
    assert_eq!(
        counts(outcome),
        Some((3, 2)),
        "the layer of one is merged, the base isn't"
    );

    let outcome = repos.write("no new commits", defaults, &[])?;
    assert_eq!(outcome, Outcome::Unchanged, "nothing is written");

    repos.commit("levels", 3)?;
    repos.both("-c commitGraph.generationVersion=1 commit-graph write --reachable --split --no-progress")?;
    repos.commit("on-levels", 1)?;
    let outcome = repos.write("on a layer without generation data", defaults, &[])?;
    assert_eq!(
        counts(outcome),
        Some((1, 2)),
        "without generation data like the layer below, whose topological levels stand in for it"
    );

    repos.both("gc -q")?;
    repos.same("git gc wrote a whole info/commit-graph file")?;
    repos.commit("on-whole", 1)?;
    let outcome = repos.write("on a whole info/commit-graph file", defaults, &[])?;
    assert_eq!(
        counts(outcome),
        Some((1, 2)),
        "the whole file is renamed into the chain as its base"
    );

    let Outcome::Written { checksum, .. } = outcome else {
        panic!("a layer was written")
    };
    for repo in [repos.ours, repos.theirs] {
        remove(&graphs(repo).join(format!("graph-{checksum}.graph")))?;
    }
    repos.commit("after-lost", 1)?;
    let outcome = repos.write("a chain naming a layer that's gone", defaults, &[])?;
    assert_eq!(
        counts(outcome),
        Some((2, 2)),
        "the layers below it stay, and its commits are written again"
    );

    for repo in [repos.ours, repos.theirs] {
        std::fs::write(repo.join(".git/objects/info/commit-graph"), b"not a commit-graph")?;
    }
    repos.commit("after-corrupt", 1)?;
    let outcome = repos.write("a corrupt info/commit-graph file", defaults, &[])?;
    assert_eq!(
        counts(outcome),
        Some((3, 2)),
        "it's passed over for the chain, and kept"
    );

    repos.commit("many", 12)?;
    let outcome = repos.write("more commits than half of each layer", defaults, &[])?;
    assert_eq!(
        counts(outcome),
        Some((31, 1)),
        "every layer is merged, and the info/commit-graph file is deleted"
    );

    for repo in [repos.ours, repos.theirs] {
        std::fs::write(graphs(repo).join("commit-graph-chain.lock"), b"")?;
    }
    repos.commit("locked", 1)?;
    let err = write_ours(repos.ours, defaults).expect_err("the chain is locked");
    assert!(
        err.to_string().contains("commit-graph-chain.lock"),
        "the error names the lock: {err}"
    );
    let status = gix_testtools::git_command(repos.theirs)
        .args(["commit-graph", "write", "--reachable", "--split", "--no-progress"])
        .output()?
        .status;
    assert_eq!(status.code(), Some(128), "Git dies on the lock too");
    repos.same("a stale lock")?;
    for repo in [repos.ours, repos.theirs] {
        remove(&graphs(repo).join("commit-graph-chain.lock"))?;
    }
    let outcome = repos.write("once the lock is removed", defaults, &[])?;
    assert_eq!(counts(outcome), Some((1, 2)), "the commit is written");

    repos.commit("multiple", 8)?;
    let outcome = repos.write(
        "a size multiple of four",
        Options {
            size_multiple: 4,
            ..defaults
        },
        &["--size-multiple=4"],
    )?;
    assert_eq!(
        counts(outcome),
        Some((40, 1)),
        "the base of 31 is merged too, being at most four times nine"
    );

    repos.commit("limit", 3)?;
    let outcome = repos.write(
        "at most two commits",
        Options {
            max_commits: 2,
            ..defaults
        },
        &["--max-commits=2"],
    )?;
    assert_eq!(
        counts(outcome),
        Some((43, 1)),
        "Git merges while the new layer would hold more than that"
    );

    gix_testtools::git(repos.ours, "commit-graph verify --no-progress")?;
    gix_testtools::git(repos.ours, "fsck --no-progress")?;
    Ok(())
}

#[test]
fn commit_from_bytes_reads_what_git_reads() -> gix_testtools::Result {
    let kind = gix_hash::Kind::Sha1;
    let tree = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
    let parent1 = "1111111111111111111111111111111111111111";
    let parent2 = "abcdefabcdefabcdefabcdefabcdefabcdefabcd";
    let id = |hex: &str| ObjectId::from_hex(hex.to_ascii_lowercase().as_bytes());
    let read = |text: &str| Commit::from_bytes(text.as_bytes(), kind);
    let with_lines = |lines: &str| read(&format!("tree {tree}\nparent {parent1}\n{lines}"));
    let date = |lines: &str| with_lines(lines).map(|commit| commit.committer_timestamp);

    assert_eq!(
        read(&format!(
            "tree {tree}\nparent {parent1}\nparent {}\nauthor A <a@example.com> 1 +0000\ncommitter C <c@example.com> 1700000000 +0100\n\nmessage\n",
            parent2.to_ascii_uppercase()
        )),
        Some(Commit {
            tree_id: id(tree)?,
            parent_ids: vec![id(parent1)?, id(parent2)?],
            committer_timestamp: 1700000000,
        }),
        "the tree, the parents in their order with hexadecimal digits of either case, and the committer time"
    );

    let author = "author A <a@example.com> 1 +0000\n";
    for (lines, expected, why) in [
        (
            format!("{author}committer C <c> \t 42 +0000\n"),
            42,
            "spaces and tabs before the time are skipped",
        ),
        (
            format!("{author}committer C <c> 123abc\n"),
            123,
            "the time ends where its digits do",
        ),
        (
            format!("{author}committer C <c> 12 x <d> 34 +0000\n"),
            34,
            "the time follows the last '>'",
        ),
        (
            format!("{author}committer C <c> -2 +0000\n"),
            u64::MAX - 1,
            "a negative time wraps around, as strtoumax() does",
        ),
        (
            format!("{author}committer C <c> 99999999999999999999 +0000\n"),
            u64::MAX,
            "too large a time saturates",
        ),
        (
            format!("{author}committer C <c> x1 +0000\n"),
            0,
            "a time must start with a digit or '-'",
        ),
        (format!("{author}committer C <c>\n"), 0, "without a time"),
        (format!("{author}committer C no email 5\n"), 0, "without a '>'"),
        (
            format!("{author}committer C <c> 5"),
            0,
            "without the newline that ends the line",
        ),
        (
            "committer C <c> 5 +0000\n".to_owned(),
            0,
            "without an author line first",
        ),
        (
            format!("{author}encoding x\ncommitter C <c> 5 +0000\n"),
            0,
            "unless the committer line follows the author line",
        ),
        ("\nmessage\n".to_owned(), 0, "without either"),
    ] {
        assert_eq!(date(&lines), Some(expected), "{why}");
    }

    for (text, why) in [
        (
            format!("parent {parent1}\ntree {tree}\n{author}"),
            "the tree comes first",
        ),
        (format!("tree {}\n{author}", &tree[1..]), "the tree's hash is whole"),
        (format!("tree {tree}x{author}"), "the tree line ends after the hash"),
        (format!("tree {tree}\n"), "the tree line is followed by more"),
        (
            format!("tree g{}\n{author}", &tree[1..]),
            "the tree's hash is hexadecimal",
        ),
        (
            format!("tree {tree}\nparent {}\n{author}", &parent1[1..]),
            "a parent's hash is whole",
        ),
        (
            format!("tree {tree}\nparent {parent1}\n"),
            "like Git, a parent line is followed by more",
        ),
    ] {
        assert_eq!(read(&text), None, "{why}");
    }
    Ok(())
}
