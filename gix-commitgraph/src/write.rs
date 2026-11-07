//! Write a commit-graph layer as `git commit-graph write --reachable --split` does.
//!
//! [`split()`] loads the commit-graph of an objects directory as Git does: from `info/commit-graph` if that file loads,
//! and else from the chain in `info/commit-graphs/`, as far as its layers load and name the layers below them. It then
//! writes the commits that are reachable from the given ones and not yet in the graph as a new layer at the top of the
//! chain. Like Git with its default `--size-multiple=2`, it first merges the newest layers into the new one, for as long
//! as each holds at most twice as many commits as the new layer would. A whole `info/commit-graph` file becomes the
//! chain's base or is merged, and the layers that the new chain doesn't name are deleted. When every commit is already in
//! the graph, nothing is written and no lock is taken.
//!
//! The files are Git's, byte for byte, with Git's default `commitGraph.generationVersion` of 2, except for one thing: no
//! layer gets changed-path Bloom filters, the `BIDX` and `BDAT` chunks that Git adds when the newest layer has them. Git
//! reads chains whose layers differ in that. Only the one objects directory is read and written, so layers in alternates
//! aren't used. And as with Git, callers must not write a commit-graph for a shallow repository, or for one with grafts
//! or replace refs, whose commits have other parents than their objects name.
use std::{
    collections::HashSet,
    io::Write as _,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use gix_error::{Result, ResultExt, bail, message};
use gix_hash::{ObjectId, oid};

use crate::{
    File, GENERATION_NUMBER_MAX, MAX_COMMITS,
    file::{
        BASE_GRAPHS_LIST_CHUNK_ID, COMMIT_DATA_CHUNK_ID, COMMIT_DATA_ENTRY_SIZE_SANS_HASH,
        EXTENDED_EDGES_LIST_CHUNK_ID, EXTENDED_EDGES_MASK, FAN_LEN, GENERATION_DATA_CHUNK_ID,
        GENERATION_DATA_OVERFLOW_CHUNK_ID, GENERATION_DATA_OVERFLOW_MASK, HEADER_LEN, LAST_EXTENDED_EDGE_MASK,
        NO_PARENT, OID_FAN_CHUNK_ID, OID_LOOKUP_CHUNK_ID, SIGNATURE,
    },
};

/// The file in `info/commit-graphs/` that names the chain's layers, base first.
const CHAIN: &str = "commit-graph-chain";
/// Git's `GENERATION_NUMBER_V2_OFFSET_MAX`: larger corrected commit date offsets go to the GDO2 chunk.
const MAX_GENERATION_DATA_OFFSET: u64 = (1 << 31) - 1;
/// Git's `GRAPH_EDGE_LAST_MASK`: a new layer holds fewer commits before layers are merged into it.
const MAX_NEW_COMMITS: usize = 0x7fff_ffff;

/// A commit as a commit-graph stores it, read from the commit's object with [`Commit::from_bytes()`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    /// The commit's tree.
    pub tree_id: ObjectId,
    /// The commit's parents, in their order.
    pub parent_ids: Vec<ObjectId>,
    /// The committer time in seconds since the Unix epoch, as Git's `parse_commit_date()` reads it.
    pub committer_timestamp: u64,
}

impl Commit {
    /// Read `data`, the body of a commit object, as Git's `parse_commit_buffer()` does when it writes a commit-graph.
    ///
    /// Git refuses a commit that doesn't start with a `tree` line, or whose `parent` lines after it aren't whole lines
    /// each followed by more, and so does this, returning `None`. Hashes may use digits of either case. The committer time
    /// is that of a `committer` line directly after an `author` line, read after the line's last `>` the way `strtoumax()`
    /// reads it, so that a leading `-` wraps it around and too large a number is `u64::MAX`. Without such a line or time,
    /// it's 0, as Git tolerates such commits.
    pub fn from_bytes(data: &[u8], object_hash: gix_hash::Kind) -> Option<Commit> {
        let tree_line_len = object_hash.len_in_hex() + 5;
        if data.len() <= tree_line_len + 1 || !data.starts_with(b"tree ") || data[tree_line_len] != b'\n' {
            return None;
        }
        let tree_id = from_hex(&data[5..tree_line_len], object_hash)?;
        let mut rest = &data[tree_line_len + 1..];
        let parent_line_len = object_hash.len_in_hex() + 7;
        let mut parent_ids = Vec::new();
        while rest.len() > parent_line_len && rest.starts_with(b"parent ") {
            if rest.len() <= parent_line_len + 1 || rest[parent_line_len] != b'\n' {
                return None;
            }
            parent_ids.push(from_hex(&rest[7..parent_line_len], object_hash)?);
            rest = &rest[parent_line_len + 1..];
        }
        Some(Commit {
            tree_id,
            parent_ids,
            committer_timestamp: commit_date(rest),
        })
    }
}

/// How [`split()`] merges layers, with the meaning of Git's options of the same names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Git's `--size-multiple`: the newest remaining layer is merged into the new one while it holds at most this many
    /// times as many commits as the new layer would. 0 means Git's default, 2, which is also the default here.
    pub size_multiple: u32,
    /// Git's `--max-commits`: layers are also merged while the new layer would hold more than this many commits.
    /// 0, the default, sets no limit.
    pub max_commits: u32,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            size_multiple: 2,
            max_commits: 0,
        }
    }
}

/// What [`split()`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Every commit was already in the graph, so nothing was written.
    Unchanged,
    /// A new layer was written at the top of the chain.
    Written {
        /// The new layer's checksum, which names its file `info/commit-graphs/graph-<checksum>.graph`.
        checksum: ObjectId,
        /// The number of commits in the new layer, those of the layers merged into it included.
        num_commits: u32,
        /// The number of layers in the chain now.
        num_layers: u32,
    },
}

/// Write the commits reachable from `commit_ids` that the commit-graph of `objects_dir` doesn't hold yet as a new layer
/// of its chain, as `git commit-graph write --split` does with `--reachable`.
///
/// `commit_ids` are where the walk starts. For `--reachable`, Git takes what each ref names, peeled, if that's a commit
/// in the object database. `find(id)` reads commit `id` from the object database with [`Commit::from_bytes()`], or
/// returns `None` if it's missing, isn't a commit or can't be read as one; an error stops the write. Only commits that
/// aren't in the graph are read, and those of the layers that are merged. Like Git, a merged commit that `find()` can't
/// return is left out, but a new commit that it can't return is an error, as is a parent that the new layer and the
/// layers below it don't hold.
///
/// The chain's lock file, `info/commit-graphs/commit-graph-chain.lock`, is taken without waiting, as Git takes it, so
/// a lock that another process holds or that a crash left behind is an error, and nothing is changed then. Like Git,
/// the directory is created before that. The new layer is first written to a temporary file named like Git's
/// `tmp_graph_XXXXXX` and flushed to disk. Its file and the chain file are read-only, as Git makes them.
pub fn split(
    objects_dir: &Path,
    commit_ids: impl IntoIterator<Item = ObjectId>,
    object_hash: gix_hash::Kind,
    mut find: impl FnMut(&oid) -> Result<Option<Commit>>,
    options: Options,
) -> Result<Outcome> {
    let layers = load(objects_dir, object_hash);
    let mut commits = new_commits(commit_ids, &layers, &mut find)?;
    if commits.is_empty() {
        return Ok(Outcome::Unchanged);
    }
    if commits.len() >= MAX_NEW_COMMITS {
        bail!("too many commits to write graph");
    }
    let kept = layers_kept(&layers, commits.len(), options)?;
    for layer in &layers[kept..] {
        for commit_id in layer.iter_ids() {
            if let Some(commit) = find(commit_id)? {
                commits.push((commit_id.to_owned(), commit));
            }
        }
    }
    commits.sort_by(|a, b| a.0.cmp(&b.0));
    // A commit in more than one layer is unexpected, but Git doesn't refuse it.
    commits.dedup_by(|a, b| a.0 == b.0);

    // Like Git, a chain with a layer that has no generation data is read for topological levels only, and a new
    // layer gets generation data unless the one below it has none.
    let read_generation_data = layers.iter().all(File::has_generation_data);
    let generation_data = kept == 0 || layers[kept - 1].has_generation_data();
    let layer = Layer::new(commits, &layers[..kept], read_generation_data, generation_data)?;
    let bases: Vec<_> = layers[..kept]
        .iter()
        .map(|base| (base.path().to_owned(), base.checksum().to_owned()))
        .collect();
    // Windows renames or deletes no file that's still mapped, so the layers are closed first, as Git closes them.
    drop(layers);
    write_files(objects_dir, &layer, &bases, object_hash)
}

/// The commit-graph of `objects_dir` as Git's `prepare_commit_graph()` loads it, base layer first.
///
/// That's the whole `info/commit-graph` file if it loads, and else the layers that `info/commit-graphs/commit-graph-chain`
/// names, up to the first one that doesn't load or whose base layers aren't those below it.
fn load(objects_dir: &Path, object_hash: gix_hash::Kind) -> Vec<File> {
    let info = objects_dir.join("info");
    if let Ok(file) = File::at(info.join("commit-graph"))
        && file.object_hash() == object_hash
    {
        return vec![file];
    }
    let dir = info.join("commit-graphs");
    let Ok(chain) = std::fs::read(dir.join(CHAIN)) else {
        return Vec::new();
    };
    let hex_len = object_hash.len_in_hex();
    let mut layers: Vec<File> = Vec::new();
    let mut checksums: Vec<ObjectId> = Vec::new();
    // Like Git, read no more lines than the file has room for, which leaves out a file shorter than one hash.
    for line in chain.split(|byte| *byte == b'\n').take(chain.len() / (hex_len + 1)) {
        let Some(checksum) = from_hex(line, object_hash) else {
            break;
        };
        let name = std::str::from_utf8(line).expect("hexadecimal digits are ASCII");
        let Ok(layer) = File::at(dir.join(format!("graph-{name}.graph"))) else {
            break;
        };
        let base_ids: Vec<&oid> = layer.iter_base_graph_ids().collect();
        let names_layers_below = layer.object_hash() == object_hash
            && base_ids.len() >= layers.len()
            && layers
                .iter()
                .zip(&checksums)
                .zip(&base_ids)
                .all(|((below, named), base_id)| below.checksum() == named.as_ref() && *base_id == named.as_ref());
        if !names_layers_below {
            break;
        }
        layers.push(layer);
        checksums.push(checksum);
    }
    layers
}

/// The commits reachable from `commit_ids` that `layers` don't hold, sorted, as Git's `close_reachable()` and
/// `copy_oids_to_commits()` collect them: the walk doesn't go past commits in the graph.
fn new_commits(
    commit_ids: impl IntoIterator<Item = ObjectId>,
    layers: &[File],
    find: &mut impl FnMut(&oid) -> Result<Option<Commit>>,
) -> Result<Vec<(ObjectId, Commit)>> {
    let mut seen = HashSet::new();
    let mut queue: Vec<ObjectId> = commit_ids.into_iter().filter(|id| seen.insert(*id)).collect();
    let mut commits = Vec::new();
    let mut unreadable = Vec::new();
    let mut next = 0;
    while let Some(&commit_id) = queue.get(next) {
        next += 1;
        if layers.iter().any(|layer| layer.lookup(commit_id).is_some()) {
            continue;
        }
        match find(&commit_id)? {
            Some(commit) => {
                queue.extend(commit.parent_ids.iter().filter(|id| seen.insert(**id)));
                commits.push((commit_id, commit));
            }
            None => unreadable.push(commit_id),
        }
    }
    if let Some(commit_id) = unreadable.iter().min() {
        bail!("unable to parse commit {commit_id}");
    }
    commits.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(commits)
}

/// How many of `layers`, counted from the base, stay below a new layer of `num_new` commits, as Git's
/// `split_graph_merge_strategy()` decides it.
fn layers_kept(layers: &[File], num_new: usize, options: Options) -> Result<usize> {
    let size_multiple = u64::from(if options.size_multiple == 0 {
        2
    } else {
        options.size_multiple
    });
    let max_commits = u64::from(options.max_commits);
    let mut num_commits = num_new as u64;
    let mut kept = layers.len();
    while kept > 0 {
        let layer_commits = u64::from(layers[kept - 1].num_commits());
        if layer_commits > size_multiple * num_commits && (max_commits == 0 || num_commits <= max_commits) {
            break;
        }
        if num_commits + layer_commits > u64::from(u32::MAX) {
            bail!("cannot merge graphs with {num_commits}, {layer_commits} commits");
        }
        num_commits += layer_commits;
        kept -= 1;
    }
    Ok(kept)
}

/// A parent of a commit in the new layer.
#[derive(Clone, Copy)]
enum Parent {
    /// The commit at this index in the new layer.
    Here(usize),
    /// A commit in a layer below, with what that layer stores about it.
    Below {
        position: u32,
        topo_level: u32,
        generation: u64,
    },
}

/// A commit of the new layer, with what its file stores about it.
struct Entry {
    id: ObjectId,
    tree_id: ObjectId,
    /// The graph positions of its parents, in order.
    parents: Vec<u32>,
    committer_timestamp: u64,
    topo_level: u32,
    /// The corrected commit date.
    generation: u64,
}

impl Entry {
    /// The offset that the GDA2 chunk stores: the corrected commit date minus the commit date that the layer keeps, in
    /// its 34 bits.
    fn generation_offset(&self) -> u64 {
        self.generation.wrapping_sub(self.committer_timestamp & ((1 << 34) - 1))
    }
}

/// The new layer: its commits in the order of their IDs, and how its file is laid out.
struct Layer {
    commits: Vec<Entry>,
    /// Whether the file gets a GDA2 chunk, and a GDO2 chunk if an offset needs it.
    generation_data: bool,
    num_overflows: usize,
    num_extra_edges: usize,
}

impl Layer {
    /// Resolve the parents of `commits`, which are sorted and unique, to their positions in the new layer or the layers
    /// `below` it, and compute each commit's topological level and corrected commit date as Git does.
    ///
    /// A parent in a layer below has the generation that layer stores if `read_generation_data`, and else, like with Git,
    /// its topological level in its place.
    fn new(
        commits: Vec<(ObjectId, Commit)>,
        below: &[File],
        read_generation_data: bool,
        generation_data: bool,
    ) -> Result<Layer> {
        let mut starts = Vec::with_capacity(below.len());
        let mut base_commits = 0u64;
        for file in below {
            starts.push(base_commits as u32);
            base_commits += u64::from(file.num_commits());
        }
        if base_commits + commits.len() as u64 > u64::from(MAX_COMMITS) {
            bail!("too many commits to write graph");
        }
        let base_commits = base_commits as u32;

        let mut parents = Vec::with_capacity(commits.len());
        for (commit_id, commit) in &commits {
            let mut resolved = Vec::with_capacity(commit.parent_ids.len());
            for parent_id in &commit.parent_ids {
                if let Ok(index) = commits.binary_search_by(|(id, _)| id.cmp(parent_id)) {
                    resolved.push(Parent::Here(index));
                    continue;
                }
                // Like Git, look from the newest layer down.
                let found = below
                    .iter()
                    .zip(&starts)
                    .rev()
                    .find_map(|(file, start)| Some((file, *start, file.lookup(parent_id)?)));
                let Some((file, start, pos)) = found else {
                    bail!("missing parent {parent_id} for commit {commit_id}");
                };
                let topo_level = file.commit_at(pos).generation();
                let generation = match file.corrected_commit_date(pos)? {
                    Some(generation) if read_generation_data => generation,
                    _ => u64::from(topo_level),
                };
                let position = start + pos.0;
                resolved.push(Parent::Below {
                    position,
                    topo_level,
                    generation,
                });
            }
            parents.push(resolved);
        }

        let generations = generations(&commits, &parents)?;
        let mut num_extra_edges = 0;
        let commits: Vec<Entry> = commits
            .into_iter()
            .zip(parents)
            .zip(generations)
            .map(|(((id, commit), parents), (topo_level, generation))| {
                if parents.len() > 2 {
                    num_extra_edges += parents.len() - 1;
                }
                Entry {
                    id,
                    tree_id: commit.tree_id,
                    parents: parents
                        .into_iter()
                        .map(|parent| match parent {
                            Parent::Here(index) => base_commits + index as u32,
                            Parent::Below { position, .. } => position,
                        })
                        .collect(),
                    committer_timestamp: commit.committer_timestamp,
                    topo_level,
                    generation,
                }
            })
            .collect();
        let num_overflows = if generation_data {
            commits
                .iter()
                .filter(|commit| commit.generation_offset() > MAX_GENERATION_DATA_OFFSET)
                .count()
        } else {
            0
        };
        Ok(Layer {
            commits,
            generation_data,
            num_overflows,
            num_extra_edges,
        })
    }
}

/// The topological level and corrected commit date of each of `commits`, computed parents first, as Git's
/// `compute_reachable_generation_numbers()` computes them, without recursion.
fn generations(commits: &[(ObjectId, Commit)], parents: &[Vec<Parent>]) -> Result<Vec<(u32, u64)>> {
    let mut generations = vec![(0u32, 0u64); commits.len()];
    let mut done = vec![false; commits.len()];
    let mut on_stack = vec![false; commits.len()];
    let mut stack = Vec::new();
    for start in 0..commits.len() {
        if done[start] {
            continue;
        }
        on_stack[start] = true;
        stack.push(start);
        while let Some(&current) = stack.last() {
            let pending = parents[current].iter().find_map(|parent| match *parent {
                Parent::Here(index) if !done[index] => Some(index),
                _ => None,
            });
            if let Some(index) = pending {
                if on_stack[index] {
                    bail!("commit {} is its own ancestor", commits[index].0);
                }
                on_stack[index] = true;
                stack.push(index);
                continue;
            }
            stack.pop();
            on_stack[current] = false;
            let (max_level, max_generation) = parents[current]
                .iter()
                .map(|parent| match *parent {
                    Parent::Here(index) => generations[index],
                    Parent::Below {
                        topo_level, generation, ..
                    } => (topo_level, generation),
                })
                .fold((0, 0), |(level, generation), (parent_level, parent_generation)| {
                    (level.max(parent_level), generation.max(parent_generation))
                });
            let date = commits[current].1.committer_timestamp;
            generations[current] = (
                max_level.min(GENERATION_NUMBER_MAX - 1) + 1,
                if date != 0 && date > max_generation {
                    date
                } else {
                    max_generation.wrapping_add(1)
                },
            );
            done[current] = true;
        }
    }
    Ok(generations)
}

/// Write `layer` into `info/commit-graphs/` of `objects_dir` on top of the layers `bases`, given by their file and
/// checksum, then name it in the chain file and delete the layers it no longer names, as Git's
/// `write_commit_graph_file()` and `expire_commit_graphs()` do.
fn write_files(
    objects_dir: &Path,
    layer: &Layer,
    bases: &[(PathBuf, ObjectId)],
    object_hash: gix_hash::Kind,
) -> Result<Outcome> {
    let Ok(num_bases) = u8::try_from(bases.len()) else {
        bail!("cannot write a commit-graph layer on {} base layers", bases.len());
    };
    let dir = objects_dir.join("info").join("commit-graphs");
    std::fs::create_dir_all(&dir).or_raise(|| message!("unable to create leading directories of {}", dir.display()))?;
    let lock_path = dir.join(format!("{CHAIN}.lock"));
    let mut lock =
        Created::new(lock_path.clone()).or_raise(|| message!("Unable to create '{}'", lock_path.display()))?;
    let mut temporary = Created::temporary(&dir).or_raise(|| message("unable to create temporary graph layer"))?;
    let base_checksums: Vec<ObjectId> = bases.iter().map(|(_, checksum)| *checksum).collect();
    let checksum = write_layer(temporary.file(), layer, &base_checksums, num_bases, object_hash)
        .or_raise(|| message!("Could not write the commit-graph layer at {}", temporary.path.display()))?;
    temporary
        .close(true)
        .or_raise(|| message!("Could not write the commit-graph layer at {}", temporary.path.display()))?;

    let file_name = |checksum: &oid| format!("graph-{checksum}.graph");
    match bases.last() {
        // A whole `info/commit-graph` file is the base now, so it moves into the chain's directory.
        Some((path, checksum)) => {
            let destination = dir.join(file_name(checksum));
            if *path != destination {
                rename(path, &destination).or_raise(|| message("failed to rename base commit-graph file"))?;
            }
        }
        None => {
            remove_file(&objects_dir.join("info").join("commit-graph")).ok();
        }
    }
    let names: Vec<String> = base_checksums
        .iter()
        .chain([&checksum])
        .map(|id| file_name(id))
        .collect();
    temporary
        .rename(&dir.join(file_name(&checksum)))
        .or_raise(|| message("failed to rename temporary commit-graph file"))?;
    let mut chain = String::new();
    for id in base_checksums.iter().chain([&checksum]) {
        chain.push_str(&id.to_string());
        chain.push('\n');
    }
    lock.file()
        .write_all(chain.as_bytes())
        .and_then(|()| lock.close(false))
        .and_then(|()| lock.rename(&dir.join(CHAIN)))
        .or_raise(|| {
            message!(
                "Could not write the commit-graph chain at {}",
                dir.join(CHAIN).display()
            )
        })?;
    expire(&dir, &names);
    Ok(Outcome::Written {
        checksum,
        num_commits: layer.commits.len() as u32,
        num_layers: names.len() as u32,
    })
}

/// Write `layer` as a commit-graph file on top of the layers with `base_checksums` to `file`, and return the checksum
/// that ends it.
fn write_layer(
    file: &mut std::fs::File,
    layer: &Layer,
    base_checksums: &[ObjectId],
    num_bases: u8,
    object_hash: gix_hash::Kind,
) -> Result<ObjectId> {
    let mut out = gix_hash::io::Write::new(std::io::BufWriter::new(file), object_hash);
    write_chunks(&mut out, layer, base_checksums, num_bases, object_hash).or_raise(|| message("Could not write"))?;
    let checksum = out.hash.try_finalize()?;
    out.inner
        .write_all(checksum.as_slice())
        .and_then(|()| out.inner.flush())
        .or_raise(|| message("Could not write"))?;
    Ok(checksum)
}

/// Write the header and chunks of `layer` to `out`, in the order Git writes them.
fn write_chunks(
    out: &mut impl std::io::Write,
    layer: &Layer,
    base_checksums: &[ObjectId],
    num_bases: u8,
    object_hash: gix_hash::Kind,
) -> std::io::Result<()> {
    let hash_len = object_hash.len_in_bytes();
    let num_commits = layer.commits.len();
    let mut chunks = gix_chunk::file::Index::for_writing();
    chunks.plan_chunk(OID_FAN_CHUNK_ID, (FAN_LEN * 4) as u64);
    chunks.plan_chunk(OID_LOOKUP_CHUNK_ID, (num_commits * hash_len) as u64);
    chunks.plan_chunk(
        COMMIT_DATA_CHUNK_ID,
        (num_commits * (hash_len + COMMIT_DATA_ENTRY_SIZE_SANS_HASH)) as u64,
    );
    if layer.generation_data {
        chunks.plan_chunk(GENERATION_DATA_CHUNK_ID, (num_commits * 4) as u64);
        if layer.num_overflows > 0 {
            chunks.plan_chunk(GENERATION_DATA_OVERFLOW_CHUNK_ID, (layer.num_overflows * 8) as u64);
        }
    }
    if layer.num_extra_edges > 0 {
        chunks.plan_chunk(EXTENDED_EDGES_LIST_CHUNK_ID, (layer.num_extra_edges * 4) as u64);
    }
    if !base_checksums.is_empty() {
        chunks.plan_chunk(BASE_GRAPHS_LIST_CHUNK_ID, (base_checksums.len() * hash_len) as u64);
    }

    out.write_all(SIGNATURE)?;
    out.write_all(&[1, object_hash as u8, chunks.num_chunks() as u8, num_bases])?;
    let mut chunk = chunks.into_write(out, HEADER_LEN)?;
    while let Some(chunk_id) = chunk.next_chunk() {
        match chunk_id {
            OID_FAN_CHUNK_ID => {
                let mut count = 0;
                for first_byte in 0..=u8::MAX {
                    while layer
                        .commits
                        .get(count)
                        .is_some_and(|commit| commit.id.first_byte() == first_byte)
                    {
                        count += 1;
                    }
                    chunk.write_all(&(count as u32).to_be_bytes())?;
                }
            }
            OID_LOOKUP_CHUNK_ID => {
                for commit in &layer.commits {
                    chunk.write_all(commit.id.as_slice())?;
                }
            }
            COMMIT_DATA_CHUNK_ID => {
                let mut num_extra_edges = 0;
                for commit in &layer.commits {
                    chunk.write_all(commit.tree_id.as_slice())?;
                    let parent1 = commit.parents.first().copied().unwrap_or(NO_PARENT);
                    let parent2 = match commit.parents.len() {
                        0 | 1 => NO_PARENT,
                        2 => commit.parents[1],
                        num_parents => {
                            let first_extra_edge = EXTENDED_EDGES_MASK | num_extra_edges;
                            num_extra_edges += num_parents as u32 - 1;
                            first_extra_edge
                        }
                    };
                    let date = commit.committer_timestamp;
                    let level_and_date = (commit.topo_level << 2) | ((date >> 32) & 0x3) as u32;
                    for word in [parent1, parent2, level_and_date, date as u32] {
                        chunk.write_all(&word.to_be_bytes())?;
                    }
                }
            }
            GENERATION_DATA_CHUNK_ID => {
                let mut num_overflows = 0;
                for commit in &layer.commits {
                    let offset = commit.generation_offset();
                    let entry = if offset > MAX_GENERATION_DATA_OFFSET {
                        num_overflows += 1;
                        GENERATION_DATA_OVERFLOW_MASK | (num_overflows - 1)
                    } else {
                        offset as u32
                    };
                    chunk.write_all(&entry.to_be_bytes())?;
                }
            }
            GENERATION_DATA_OVERFLOW_CHUNK_ID => {
                for commit in &layer.commits {
                    let offset = commit.generation_offset();
                    if offset > MAX_GENERATION_DATA_OFFSET {
                        chunk.write_all(&offset.to_be_bytes())?;
                    }
                }
            }
            EXTENDED_EDGES_LIST_CHUNK_ID => {
                for commit in layer.commits.iter().filter(|commit| commit.parents.len() > 2) {
                    let (last, others) = commit.parents[1..]
                        .split_last()
                        .expect("a commit with more than two parents has more after the first");
                    for position in others {
                        chunk.write_all(&position.to_be_bytes())?;
                    }
                    chunk.write_all(&(last | LAST_EXTENDED_EDGE_MASK).to_be_bytes())?;
                }
            }
            BASE_GRAPHS_LIST_CHUNK_ID => {
                for checksum in base_checksums {
                    chunk.write_all(checksum.as_slice())?;
                }
            }
            unknown => unreachable!("BUG: chunk {unknown:?} was planned but isn't written"),
        }
    }
    Ok(())
}

/// Delete the layers in `dir` whose file names aren't `names`, as Git's `expire_commit_graphs()` does with its default
/// expiry time, now. Files changed later than that are kept, like those that aren't layers.
fn expire(dir: &Path, names: &[String]) {
    let Some(now) = seconds(SystemTime::now()) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.ends_with(".graph") || names.iter().any(|kept| *kept == name) {
            continue;
        }
        // Git's `stat()` follows symbolic links, and keeps a file changed before 1970, whose time it reads as too large.
        let path = entry.path();
        let changed = std::fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(seconds);
        if changed.is_some_and(|changed| changed <= now) {
            remove_file(&path).ok();
        }
    }
}

/// `time` in whole seconds since the Unix epoch, as Git compares file times, or `None` before it.
fn seconds(time: SystemTime) -> Option<u64> {
    time.duration_since(UNIX_EPOCH).ok().map(|since| since.as_secs())
}

/// A file that's removed again unless it was renamed into place, like Git's lock files and temporary files.
struct Created {
    path: PathBuf,
    file: Option<std::fs::File>,
    renamed: bool,
}

impl Created {
    /// Create the file at `path`, which mustn't exist.
    fn new(path: PathBuf) -> std::io::Result<Self> {
        let file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        Ok(Created {
            path,
            file: Some(file),
            renamed: false,
        })
    }

    /// Create a file in `dir` named like Git's `tmp_graph_XXXXXX`, with six random letters or digits.
    fn temporary(dir: &Path) -> std::io::Result<Self> {
        use std::hash::{BuildHasher, Hasher};
        const CHARACTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        let mut attempts = 0;
        loop {
            let mut bits = std::collections::hash_map::RandomState::new().build_hasher().finish();
            let suffix: String = (0..6)
                .map(|_| {
                    let character = CHARACTERS[(bits % CHARACTERS.len() as u64) as usize];
                    bits /= CHARACTERS.len() as u64;
                    char::from(character)
                })
                .collect();
            match Self::new(dir.join(format!("tmp_graph_{suffix}"))) {
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists && attempts < 100 => attempts += 1,
                result => return result,
            }
        }
    }

    fn file(&mut self) -> &mut std::fs::File {
        self.file.as_mut().expect("the file stays open until it's closed")
    }

    /// Close the file, read-only, as Git makes its commit-graph files, and flushed to disk first if `sync` is set.
    fn close(&mut self, sync: bool) -> std::io::Result<()> {
        if let Some(file) = self.file.take() {
            if sync {
                file.sync_all()?;
            }
            let mut permissions = file.metadata()?.permissions();
            permissions.set_readonly(true);
            file.set_permissions(permissions)?;
        }
        Ok(())
    }

    /// Rename the closed file to `to`, replacing a file there, and keep it.
    fn rename(&mut self, to: &Path) -> std::io::Result<()> {
        self.close(false)?;
        rename(&self.path, to)?;
        self.renamed = true;
        Ok(())
    }
}

impl Drop for Created {
    fn drop(&mut self) {
        drop(self.file.take());
        if !self.renamed {
            remove_file(&self.path).ok();
        }
    }
}

/// Rename `from` to `to`, replacing a file there. Windows replaces no read-only file, as Git's commit-graph files are,
/// so like Git for Windows, it's made writable first.
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    retried(|| match std::fs::rename(from, to) {
        #[cfg(windows)]
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied && is_read_only(to) => {
            make_writable(to)?;
            std::fs::rename(from, to)
        }
        result => result,
    })
}

/// Remove the file at `path`. Windows removes no read-only file, so like Git for Windows, it's made writable first.
fn remove_file(path: &Path) -> std::io::Result<()> {
    retried(|| match std::fs::remove_file(path) {
        #[cfg(windows)]
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied && is_read_only(path) => {
            make_writable(path)?;
            std::fs::remove_file(path)
        }
        result => result,
    })
}

/// Run `operation`, and on Windows, run it again a few times after short waits while it's denied, as Git for Windows
/// does: another process, like a virus scanner, may have had the file open at the wrong moment.
fn retried(mut operation: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    #[cfg(windows)]
    for delay in [0, 1, 10, 20, 40] {
        match operation() {
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            result => return result,
        }
    }
    operation()
}

#[cfg(windows)]
fn is_read_only(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| metadata.permissions().readonly())
}

#[cfg(windows)]
fn make_writable(path: &Path) -> std::io::Result<()> {
    let mut permissions = std::fs::metadata(path)?.permissions();
    #[allow(
        clippy::permissions_set_readonly_false,
        reason = "on Windows, this only clears the read-only attribute"
    )]
    permissions.set_readonly(false);
    std::fs::set_permissions(path, permissions)
}

/// Git's `parse_commit_date()`, given what follows a commit's `parent` lines.
fn commit_date(data: &[u8]) -> u64 {
    if data.len() <= 6 || !data.starts_with(b"author") {
        return 0;
    }
    let committer = data
        .iter()
        .position(|byte| *byte == b'\n')
        .map_or(&data[data.len()..], |end| &data[end + 1..]);
    if committer.len() <= 9 || !committer.starts_with(b"committer") {
        return 0;
    }
    let Some(end) = committer.iter().position(|byte| *byte == b'\n') else {
        return 0;
    };
    let line = &committer[..end];
    let Some(email_end) = line.iter().rposition(|byte| *byte == b'>') else {
        return 0;
    };
    let mut time = &line[email_end + 1..];
    // Git's `isspace()`, which differs from C's.
    while let [b' ' | b'\t' | b'\n' | b'\r', rest @ ..] = time {
        time = rest;
    }
    match time.first() {
        Some(b'0'..=b'9' | b'-') => strtoumax(time),
        _ => 0,
    }
}

/// C's `strtoumax(text, NULL, 10)` on `text`, which starts with a digit or `-`, as Git passes it.
fn strtoumax(text: &[u8]) -> u64 {
    let (negative, digits) = match text.strip_prefix(b"-") {
        Some(digits) => (true, digits),
        None => (false, text),
    };
    let digits = &digits[..digits.iter().take_while(|byte| byte.is_ascii_digit()).count()];
    if digits.is_empty() {
        return 0;
    }
    let value = digits.iter().try_fold(0u64, |value, digit| {
        value.checked_mul(10)?.checked_add(u64::from(digit - b'0'))
    });
    match value {
        None => u64::MAX,
        Some(value) if negative => value.wrapping_neg(),
        Some(value) => value,
    }
}

/// Decode `hex` as Git's `get_oid_hex()` does, which takes digits of either case, if it's as long as a hash.
fn from_hex(hex: &[u8], object_hash: gix_hash::Kind) -> Option<ObjectId> {
    let mut id = ObjectId::null(object_hash);
    let bytes = id.as_mut_slice();
    if hex.len() != 2 * bytes.len() {
        return None;
    }
    for (byte, pair) in bytes.iter_mut().zip(hex.chunks_exact(2)) {
        let digit = |character: u8| char::from(character).to_digit(16);
        *byte = ((digit(pair[0])? << 4) | digit(pair[1])?) as u8;
    }
    Some(id)
}
