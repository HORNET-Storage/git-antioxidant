### gitoxide

**gix** is a command-line interface (*CLI*) to access git repositories in various ways best described as low-level
for use by experts or those validating functionality in real-world scenarios. Performance and efficiency are staples
of the implementation.

**ein** is reserved for one-off tools that are useful to many, and will one day implement a truly unique workflow
with the potential to become the preferred way to interact with git repositories.

Please note that all functionality comes from the `gitoxide-core` library, which mirrors these capabilities
and itself relies on all `gix-*` crates. It's not meant for consumption, for application development, please use `gix`.

* **the `ein` program** - convenient and for humans
    * [x] **init** - initialize a new non-bare repository with a `main` branch
    * [ ] **clone** - initialize a local copy of a remote repository
    * **tools**
        * [x] **organize** - find all git repositories and place them in directories according to their remote paths
        * [x] **find** - find all git repositories in a given directory - useful for tools like [skim][skim]
        * [x] **estimate-hours** - estimate the time invested into a repository by evaluating commit dates.
            * Based on the [git-hours] algorithm.
            * See the [discussion][git-hours-discussion] for some performance data.
* **the `gix` program** _(plumbing)_ - lower level commands for use during development
    - As its main purpose is to help running the latest improvements in the real world, it's self-documenting without
      duplicating its features here. Use `gix --help` to start discovery.

[skim]: https://github.com/lotabout/skim
[git-hours]: https://github.com/kimmobrunfeldt/git-hours/blob/8aaeee237cb9d9028e7a2592a25ad8468b1f45e4/index.js#L114-L143
[git-hours-discussion]: https://github.com/GitoxideLabs/gitoxide/discussions/78

### Plumbing Workflow Overview

This overview intentionally ignores `gix` CLI availability. It tracks whether the plumbing exists to implement a typical
Git command in an application or a future porcelain.

Items from the historical `gix` 1.0 tracking issue are folded into the relevant crate sections below if they still match
today's code and goals.

* **workflows already supported in plumbing**
    * [x] `clone`, `fetch`, `ls-refs` and shallow variants
    * [x] `commit` and low-level ref/object/index mutation
    * [x] `status` and worktree-vs-index comparison
    * [x] blob and tree diffing - mainly `gix-diff` and `gix`
    * [x] `merge-base`, revision parsing and commit description
    * [x] worktree streaming, archive creation and low-level checkout
    * [x] `reset` - mainly `gix`, `gix-worktree-state`
    * [x] `merge` of one commit with the `ort` strategy - mainly `gix`, `gix-merge`, `gix-hook`
    * [x] `rebase` with the merge backend - mainly `gix`, `gix-rebase`, `gix-sequencer`, `gix-merge`, `gix-hook`
    * [x] `push` - mainly `gix`, `gix-protocol`, `gix-transport`
    * [x] discovery and execution of client-side hooks - mainly `gix-hook`, `gix`
* **common workflows that still need plumbing across crates**
    * [ ] `checkout`, `switch` and `restore` - mainly `gix`, `gix-worktree-state`, `gix-index`, `gix-filter`, `gix-hook`
    * [ ] `cherry-pick` and `revert` - mainly `gix`, `gix-merge`, `gix-cherry-pick`, `gix-sequencer`, `gix-rerere`, `gix-hook`
    * [ ] octopus merges, other merge strategies, and the apply backend of `rebase` - mainly `gix`, `gix-merge`, `gix-rebase`, `gix-apply`
    * [ ] autostash and rerere - mainly `gix`, `gix-stash`, `gix-rerere`
    * [ ] `bisect` - mainly `gix-bisect`, `gix-sequencer`, `gix-revision`, `gix-revwalk`, `gix-traverse`, `gix`
    * [ ] `stash`, `am` and `apply` - mainly `gix-stash`, `gix-apply`, `gix-mailbox`, `gix`, `gix-diff`, `gix-worktree-state`, `gix-sequencer`, `gix-rerere`
    * [ ] self-contained clone, fetch and push over `ssh://` - mainly `gix`, `gix-protocol`, `gix-transport`, `gix-ssh`
* **cross-cutting parity work**
    * [ ] receive-side hooks and hooks in quarantine environments - mainly `gix-hook`, `gix`, `gix-ref`, `gix-protocol`
    * [ ] Git 3.0 compatibility (`SHA-256`, `reftable`) - mainly `gix-hash`, `gix-ref`, `gix-reftable`, `gix-protocol`, `gix-odb`
    * [ ] partial clone, promisor and bundle bootstrapping - mainly `gix-odb`, `gix-pack`, `gix-bundle`, `gix-protocol`, `gix`
    * [ ] big-repo accelerators (`commit-graph`, bitmaps, split-index, sparse-index, fsmonitor, untracked-cache) - mainly `gix-commitgraph`, `gix-pack`, `gix-index`, `gix-status`, `gix-dir`
    * [ ] incremental ancestry exclusion during commit iteration - mainly `gix-revwalk`, `gix-traverse`, `gix-revision`, `gix-commitgraph`

### gix

The top-level crate that acts as hub to all functionality provided by the `gix-*` plumbing crates.

* [x] utilities for applications to make long running operations interruptible gracefully and to support timeouts in servers.
* [x] handle `core.repositoryFormatVersion` and extensions
* [x] support for unicode-precomposition of command-line arguments (needs explicit use in parent application)
* [ ] strict object creation (validate objects referenced by newly created objects exist)
* [ ] strict hash verification (validate that objects actually have the hashes they claim to have)
* **workflow composition**
    * [ ] checkout, switch, restore and reset orchestration over refs, index and worktree mutation
        * [x] reset as `git reset` does, with `--soft`, `--mixed`, `--hard`, `--merge` and `--keep`, and the reset of the paths of a pathspec
    * [x] commit the index as `git commit` does, with its hooks, the cleanup of the message, `--amend`, merge commits and signing
    * [x] merge workflow orchestration
        * [x] merge a commit into `HEAD` as `git merge` does with its default strategy: fast-forwards, `--no-ff`, `--ff-only`, `--squash`, `--no-commit`, the default message, `ORIG_HEAD` and the hooks of merges
        * [x] persist and resume conflicted merges with [`MERGE_HEAD`](https://git-scm.com/docs/gitrepository-layout), [`MERGE_MSG`](https://git-scm.com/docs/git-merge) and [`MERGE_MODE`](https://github.com/git/git/blob/ce74208c2fa13943fffa58f168ac27a76d0eb789/path.c#L1585) compatible state, with `--continue`, `--abort` and `--quit`
        * [x] apply the result of a merge to the index and the worktree, with the stages and the markers of its conflicts
        * [ ] octopus merges, strategies other than `ort`, autostash and rerere
    * [x] rebase workflow orchestration
        * [x] rebase as `git rebase` does with its merge backend: the commands of the todo list, stops at conflicts, `edit`, `break` and failed `exec` lines, `--continue`, `--skip`, `--abort` and `--quit`, the sequence editor and the hooks of rebases
        * [ ] the apply backend, autostash, rerere and the copying of notes
    * [ ] cherry-pick and revert workflow orchestration
    * [ ] bisect workflow orchestration
    * [ ] stash workflow orchestration
    * [ ] `git am` and `git apply` workflow orchestration
        * [ ] connect mailbox ingestion, patch application, hook execution and resulting commit creation
* **Repository**
    * [x] discovery
        * [x] option to not cross file systems (default)
        * [x] handle git-common-dir
        * [x] support for `GIT_CEILING_DIRECTORIES` environment variable
        * [ ] handle other non-discovery modes and provide control over environment variable usage required in applications
    * [x] rev-parse
       - [x] handle relative paths as relative to working directory
       - [x] handle `upstream` and `push` resolution.
    * [x] rev-walk
        * [x] include tips
        * [x] exclude commits
    * [x] instantiation
    * [x] access to refs and objects
    * [x] create a pathspec-search from a set of strings
        - [ ] allow to construct Pathspecs using data structure instead of enforcing them to be passed as strings.
    * **credentials**
        * [x] run `git credential` directly
        * [x] use credential helper configuration and to obtain credentials with `gix_credentials::helper::Cascade`
    * **traverse**
        * [x] commit graphs
        * [x] make [git-notes](https://git-scm.com/docs/git-notes) accessible
        * [x] tree entries
            * [x] `core.maxTreeDepth`, from trusted configuration, for the walks through trees that read, compare, merge, blame and pack them
                - **deviation**
                    * The walks of `gix_odb::repack` and `gix-bundle` have no limit, as they remember the trees they saw and read each once.
                    * As in Git, the limit stops a tree that contains itself, but not a tree that holds another tree many times below the limit.
    * **diffs/changes**
        * [x] tree with other tree
            * [x] respect case-sensitivity of host filesystem.
            * [x] a way to access various diff related settings or use them
            * [x] respect `diff.*.textconv`, `diff.*.cachetextconv` and external diff viewers with `diff.*.command`,
              [along with support for reading `diff` gitattributes](https://github.com/git/git/blob/73876f4861cd3d187a4682290ab75c9dccadbc56/Documentation/gitattributes.txt#L699:L699).
            * **rewrite tracking**
                * [x] choose the source of each rename and copy as git's `diffcore-rename.c` does, with `gix-diff`'s rename tracker
                * [x] handle binary files correctly, and apply filters for that matter
                * [x] computation limit with observable reduction of precision when it is hit, for copies and renames separately
                * **by identity**
                    * [x] renames (sym-links are only ever compared by identity)
                    * [x] copies
                * **by similarity** - similarity factor controllable separately from renames
                    * [x] renames
                    * [x] copies
                * [x] 'find-copies-harder' - find copies with the source being the entire tree.
        * [x] tree or index with working tree
             - [x] rename tracking
             - [x] submodule status (recursive)
        * [x] diffs between modified blobs with various algorithms
        * [ ] tree with index (via index-from-tree and index)
            - [ ] rename tracking
            - [ ] submodule status (recursive)
    * [x] initialize
        * [x] Proper configuration depending on platform (e.g. ignorecase, filemode, …)
    * **Id**
        * [x] short hashes with detection of ambiguity.
    * **Commit**
        * [x] `git describe` like functionality, with optional commit-graph acceleration
        * [x] create new commit from tree
    * **Objects**
        * [x] lookup
        * [x] peel to object kind
        * [x] create signed commits, with `Repository::commit_index()`
        * [ ] create signed tags
        * **trees**
            * [x] lookup path
            * [x] edit
    * **references**
        * [x] peel to end
        * [x] ref-log access
        * [x] remote name
        * [x] find remote itself
            - [ ] respect `branch.<name>.merge` in the returned remote.
    * **remotes**
        * [x] clone
            * [x] shallow
                * [ ] include-tags when shallow is used (needs separate fetch)
                * [ ] prune non-existing shallow commits
            * [ ] [bundles](https://git-scm.com/docs/git-bundle)
        * [x] fetch
            * [x] shallow (remains shallow, options to adjust shallow boundary)
            * [ ] a way to auto-explode small packs to avoid them to pile up
            * [x] 'ref-in-want'
            * [ ] 'wanted-ref'
            * [x] standard negotiation algorithms `consecutive`, `skipping` and `noop`.
        * [x] push
            * [x] refspecs, `remote.<name>.push` and `push.default`, `--delete`, `--tags` and `--follow-tags`
            * [x] `--force`, `--force-with-lease`, `--atomic`, `--dry-run` and push options
            * [x] the `pre-push` hook and the update of remote-tracking references
            * [ ] `--mirror`, `--prune`, `--set-upstream`, `--signed`, `--force-if-includes` and push negotiation
            * [x] deltas between the objects of the pack that is sent, and against what the remote has in a thin pack,
              searched as `git pack-objects` searches them
        * [x] ls-refs
        * [x] ls-refs with ref-spec filter
        * [x] list, find by name
        * [x] create in memory
        * [ ] save to configuration on disk
        * [ ] write [`FETCH_HEAD`](https://git-scm.com/docs/gitrepository-layout)
        * [x] apply transport and remote configuration from `git-config`, including `http.*`
        * [ ] groups
        * [ ] [remote and branch files](https://github.com/git/git/blob/master/remote.c#L300)
    * [ ] execute hooks
        * [x] respect [`core.hooksPath`](https://git-scm.com/docs/git-config#Documentation/git-config.txt-corehooksPath) and the hooks of the configuration
        * [x] client-side hooks for commit, push, merge and rebase
        * [ ] client-side hooks for checkout and am
        * [ ] receive-side hooks and [`reference-transaction`](https://git-scm.com/docs/githooks#_reference_transaction)
    * **refs**
        * [ ] run transaction hooks and handle special repository states like quarantine
        * [ ] support for different backends like `files` and `reftable`
    * **main or linked worktree**
        * [ ] add files with `.gitignore` handling
            * [ ] add the changes of a worktree to its index as `git add` does, with `gix::add::plumbing::add_all()` (feature `add`)
                * [x] `--all` within a pathspec: replace or remove the entries of changed and deleted files, and add untracked
                  files that aren't ignored
                * [x] resolve conflicts with the files in the worktree
                * [x] add repositories, such as the worktrees of submodules, as the commits that their `HEAD` points to
                * [x] convert files as `.gitattributes` and the configuration ask for
                * [ ] `--update`, `--intent-to-add`, `--force`, `--chmod` and `--renormalize`
                * [ ] report pathspecs that match nothing and ignored files that a pathspec names
                * [ ] sparse checkouts and sparse indices
            * [ ] a `Repository` method that takes these inputs from the repository and its configuration and writes the index
        * [ ] checkout with conversions like clean + smudge as in `.gitattributes`
        * [ ] _diff_ index with working tree
        * [ ] sparse checkout support
        * [x] read per-worktree config if `extensions.worktreeConfig` is enabled.
        * **index**
            * [x] tree from index
            * [x] index from tree
    * **worktrees**
        * [x] open a repository with worktrees
            * [x] read locked state
            * [ ] obtain 'prunable' information
        * [x] proper handling of worktree related refs
        * [x] create a byte stream and create archives for such a stream, including worktree filters and conversions
        * [x] create linked worktrees
        * [ ] move, remove, and repair linked worktrees
        * [x] access exclude information
        * [x] access attribute information
        * [x] respect `core.worktree` configuration
            - **deviation**
                * The delicate interplay between `GIT_COMMON_DIR` and `GIT_WORK_TREE` isn't implemented.
    * **config**
        * [x] read the primitive types `boolean`, `integer`, `string`
        * [x] read and interpolate trusted paths
        * [x] low-level API for more elaborate access to all details of `git-config` files
        * [ ] a way to make changes to individual configuration files in memory
        * [ ] write configuration back
        * [ ] auto-refresh configuration values after they changed on disk
        * [ ] facilities to apply the [url-match](https://git-scm.com/docs/git-config#Documentation/git-config.txt-httplturlgt) algorithm and to [normalize urls](https://github.com/git/git/blob/be1a02a17ede4082a86dfbfee0f54f345e8b43ac/urlmatch.c#L109:L109) before comparison.
    * [x] mailmap
    * [x] object replacements (`git replace`)
    * [x] read git configuration
    * [x] merging
    * [ ] stashing
    * [ ] Use _Commit Graph_ to speed up certain queries
    * [ ] subtree
    * [x] interactive rebase status/manipulation
    * **submodules**
        * [x] handle 'old' form for reading and detect old form
        * [x] list
        * [ ] edit
* [x] API documentation
    * [ ] Some examples

### gix-actor
* [x] read and write a signature that uniquely identifies an actor within a git repository
* [x] a way to parse `name <email>` tuples (instead of full signatures) to facilitate parsing
      commit trailers.
* [x] a way to write only actors, useful for commit trailers.

### gix-hash
* types to represent hash digests to identify git objects.
* used to abstract over different kinds of hashes, like SHA1 and the upcoming SHA256
* [x] API documentation
    * [x] Some examples

### gix-chunk
* [x] decode the chunk file table of contents and provide convenient API
* [x] write the table of contents

### gix-hashtable
* [x] hashmap
* [x] hashset

### gix-utils
* Shared progress, interruption, decoding, iterator, and cache diagnostic utilities.
* Optional **progress**, **interrupt**, and **io-pipe** features enable their dependencies.
* Optional progress unit features select human-readable number and byte formatting.
* [ ] **BString Interner with Arena-Backing and arbitrary value association**
    - probably based on [`internment`](https://docs.rs/internment/latest/internment/struct.Arena.html#),
      but needs `bumpalo` support to avoid item allocations/boxing, and avoid internal `Mutex`. (key type is pointer based).

### gix-fs
* [x] probe capabilities
* [x] symlink creation and removal
* [x] file snapshots
* [x] stack abstraction

### gix-object
* *decode (zero-copy)* borrowed objects
    * [x] commit
      * [ ] parse [trailers](https://git-scm.com/docs/git-interpret-trailers#_description)
    * [x] tree
* encode owned objects
    * [x] commit
    * [x] tree
    * [x] tag
      * [x] [name validation][tagname-validation]
* [x] transform borrowed to owned objects
* [x] edit trees efficiently and write changes back
    - [ ] See if `gix-fs::InternedMap` improves performance.
* [x] API documentation
    * [x] Some examples

### gix-pack
* **packs**
    * [x] traverse pack index
    * [x] 'object' abstraction
        * [x] decode (zero copy)
        * [x] verify checksum
    * [x] simple and fast pack traversal
    * [x] decode
        * [x] full objects
        * [x] deltified objects
    * **decode**
        * _decode a pack from `Read` input_
            * [x] Add support for zlib-ng for 20% faster _decompression_ performance
            * [x] `Read` to `Iterator` of entries
                * _read as is, verify hash, and restore partial packs_
        * [x] create index from pack alone (_much faster than git_)
            * [x] resolve 'thin' packs
            * [x] stream blobs above `core.bigFileThreshold` as `git index-pack` does: hash them while they are inflated and
              write their compressed bytes into the pack as they are read, unless a delta needs one as its base
            * [ ] compare a received object with an existing object of the same id, as `git index-pack` does
    * **encode**
        * [x] Add support for zlib-ng for 2.5x _compression_ performance
        * [x] objects to entries iterator
            * [x] input objects as-is
            * [x] pack only changed objects as derived from input
            * [x] base object compression
            * [ ] delta compression
               * [x] write the deltas that Git's `diff-delta.c` writes, from an index of the base that serves several objects
               * [x] choose the base of each object as the delta search of `git pack-objects` does: its order, window, depth and
                 size rules, window memory and delta cache
               * [x] divide the search among threads that take work from each other and read the objects one at a time, as
                 `git pack-objects` does
               * [x] leave objects that a pack stores whole out of the search among the objects of that pack, and keep the delta
                 chains that a pack copies within the depth
               * [ ] compress the deltas that it keeps, as Git does when it writes a pack to a file
               * [ ] delta islands and the path walk
               * [ ] name hash version 2
               * [ ] respect the `delta=false` attribute
               * [x] write a computed delta as an entry of `data::output` (`output::Entry::from_delta()`), as the `repack` of
                 `gix-odb` does
               * [x] use them in `data::output::entry::iter_from_counts()` (`Mode::PackCopyAndDeltaSearch`), with the name
                 hashes of the counted objects, a search of the objects that it doesn't copy as deltas, the preferred bases of
                 thin packs, and Git's write order
               * [ ] copy the deltas that refer to their base by its id, as Git copies them where it packs the base
            * [x] create 'thin' pack, i.e. deltas that are based on objects the other side has.
            * [x] parallel implementation that scales perfectly
        * [x] entries to pack data iterator
        * [x] write a pack one entry at a time (`data::output::bytes::Writer`), with whole objects whose content a reader
          gives a piece at a time, compressed as they're read, or as they are in zlib's stored blocks, whose length is
          known from the object's size before its content is read (`stored_entry_len()`, `gix_zlib::stream::stored`)
        * [ ] write index along with the new pack
    * [x] **verify** pack with statistics
        * [x] brute force - less memory
        * [x] indexed - optimal speed, but more memory
    * **advanced**
        * [x] Multi-Pack index file (MIDX)
            * [x] read
            * [x] write
            * [x] verify
        * [ ] 'bitmap' file
        * [ ] promisor-aware maintenance and repack behavior
        * [ ] [special handling for networked packs](https://github.com/git/git/blob/89b43f80a514aee58b662ad606e6352e03eaeee4/packfile.c#L949:L949)
        * [ ] [detect and retry packed object reading](https://github.com/git/git/blob/89b43f80a514aee58b662ad606e6352e03eaeee4/packfile.c#L1268:L1268)
* [x] API documentation
    * [x] Some examples

### gix-odb
* **loose object store**
    * [x] traverse
    * [x] read
        * [x] into memory
        * [x] streaming
        * [x] verify checksum
    * [x] streaming write for blobs
    * [x] buffer write for small in-memory objects/non-blobs to bring IO down to open-read-close == 3 syscalls
    * [ ] read object header (size + kind) without full decompression
* **dynamic store**
    * [x] auto-refresh of on-disk state
    * [x] handles alternates
    * [x] multi-pack indices
    * [x] perfect scaling with cores
    * [x] support for pack caches, object caches and MRU for best per-thread performance.
    * [x] prefix/short-id lookup, with optional listing of ambiguous objects.
    * [x] object replacements (`git replace`)
    * [x] read an object as a stream, a piece at a time, from its loose file or from the entry of a pack that holds it
      whole, with its kind and size known before its first byte and every fault of its stored bytes an error, never a
      short read (`Handle::try_stream()`, `loose::Store::try_stream()`)
        - **deviation**
            * An object that a pack holds as a delta is rebuilt in memory first, as Git rebuilds it to read it, and the
              stream says so. Git makes no delta of a blob over `core.bigFileThreshold` in a pack that it makes, but a
              pack kept as it was fetched may hold one.
    * [x] high-speed packed object traversal without wasted CPU time
      - [ ] user defined filters
    * [ ] read object header (size + kind) without full decompression
* **sink**
    * [x] write objects and obtain id
* **alternates**
    * _resolve links between object databases_
    * [x] safe with cycles and recursive configurations
    * [x] multi-line with comments and quotes
* **promisor**
    * [ ] mark promisor packs and remember their source remote
    * [ ] fetch missing objects on demand from promisor remotes
    * [ ] support multiple promisor remotes and `extensions.partialClone`
    * [ ] make object lookups, maintenance and connectivity checks promisor-aware
* **repack** (with the `repack` feature)
    * [ ] repack the objects of a repository as `git repack` does
        * [x] combine the smallest packs and the loose objects into one pack, so that the packs form a geometric progression
          as with `--geometric`, and leave kept, promisor and cruft packs as they are
        * [x] copy deltas whose bases go into the new pack, breaking cycles and chains that are longer than the delta depth
        * [x] remove the combined packs, the multi-pack-indices that list them and the loose objects that a pack holds
        * [x] decide whether a repository needs a repack, as the auto condition of the `geometric-repack` task of
          `git maintenance` does
        * [ ] select objects by reachability, and write cruft packs
        * [x] compute deltas as `git repack` does: search the objects that aren't copied as deltas in Git's order, with the
          name hashes of its walk, and write each delta after its base
        * [ ] write multi-pack-indices and bitmaps
* [x] API documentation
    * [x] Some examples

### gix-diff

Check out the [performance discussion][gix-diff-performance] as well.

* **tree**
    * [x] changes needed to obtain _other tree_
* **blobs**
    * **patches**
        * There are various ways to generate a patch from two blobs.
        * [ ] text
        * [ ] binary
        * [ ] `git-apply` compatibility
        * [ ] merge hunks that are close enough based on line-setting (`interhunk-lines`)
        * [ ] white-space related settings
    * **lines**
        * [x] Simple line-by-line diffs powered by the `imara-diff` crate.
* **rename tracker to find renames and copies as git's `diffcore-rename.c` and `diffcore-delta.c` do**
    * [x] find blobs by exact match, preferring sources with the file name of the destination, in git's order
    * [x] find by basename: pair files whose file name is unique among the remaining sources and destinations
    * [x] find blobs by similarity check, estimated as `diffcore-delta.c` does, within `diff.renameLimit`
    * [x] heuristics to find best candidate: the four most similar sources of each destination, most similar first
    * [x] copies (`-C`, `--find-copies-harder`), with git's choice between rename and copy
    * [x] the renames of each side of a merge as merge-ort finds them, with its directory rename hints and counts
    * [ ] break rewrites (`-B`) and merge them back
    * [x] directory tracking
        - [x] by identity
        - [ ] by similarity
* [ ] pickaxe (`-S`, `-G`)
* [ ] order files (`-O`)
* **blob**
    * [x] a choice of to-worktree, to-git and to-worktree-if-needed conversions
    * [x] `textconv` filters
    * [x] special handling of files beyond the big-file threshold.
    * [x] detection of binary files by looking at header (first 8k bytes)
    * [x] caching of diff-able data
    * [x] prepare invocation of external diff program
        - [ ] pass meta-info
* [ ] working with hunks of data
* [ ] diff-heuristics match Git perfectly
* [x] API documentation
    * [ ] Examples

[gix-diff-performance]: https://github.com/GitoxideLabs/gitoxide/discussions/74

### gix-merge

* [x] three-way content-merge analysis of **blobs** with choice of how to resolve conflicts
    - [x] respect git attributes and drivers.
    - [ ] choose how to resolve conflicts on the data-structure
    - [ ] more efficient handling of paths with `merge=binary` attributes (do not load them into memory)
    - [x] produce a new blob based on data-structure containing possible resolutions
        - [x] `merge` style
        - [x] `diff3` style
        - [x] `zdiff` style
    - [ ] various newlines-related options during the merge (see https://git-scm.com/docs/git-merge#Documentation/git-merge.txt-ignore-space-change).
    - [ ] a way to control inter-hunk merging based on proximity (maybe via `gix-diff` feature which could use the same)
* [x] **tree**-diff-heuristics match Git for its test-cases
    - [x] a way to generate an index with stages, mostly conforming with Git.
    - [ ] resolve to be *ours* or the *ancestors* version of the tree.
    - [ ] submodule merges (*right now they count as conflicts if they differ*)
    - [ ] assure sparse indices are handled correctly during application - right now we refuse.
    - [ ] rewrite so that the whole logic can be proven to be correct - it's too insane now and probably has way 
          more possible states than are tested, despite best attempts.
* [x] **commits** - with handling of multiple merge bases by recursive merge-base merge
* [x] persist merge-in-progress state compatible with [`MERGE_HEAD`](https://git-scm.com/docs/gitrepository-layout), [`MERGE_MSG`](https://git-scm.com/docs/git-merge) and [`MERGE_MODE`](https://github.com/git/git/blob/ce74208c2fa13943fffa58f168ac27a76d0eb789/path.c#L1585)
    * [x] `AUTO_MERGE`, a pseudo-reference that `gix` writes and deletes through `gix-ref`
* [x] support merge continuation and abort flows as used by [`git merge --continue`](https://git-scm.com/docs/git-merge) and [`git merge --abort`](https://git-scm.com/docs/git-merge), which `gix` provides with this state
* [x] API documentation
    * [ ] Examples

### gix-blame

* [x] commit-annotations for a single file
    - [ ] progress
    - [ ] interruptibility
    - [ ] streaming
- [ ] support for worktree changes (creates virtual commit on top of `HEAD`) 
- [ ] shallow-history support
- [ ] rename tracking (track different paths through history)
- [ ] commits to ignore
- [ ] pass all blame-cornercases (from Git)
* **Performance-Improvements**
    * Without the following the performance isn't competitive with Git.
    1. Implement custom graph walk which won't run down parents that don't have the path in question.
    2. Implement access of trees from commit-graph and fill that information into the traversal info by default.
    3. commit-graph with bloom filter, used to quickly check if a commit has a path.
* [x] API documentation
    * [ ] Examples

### gix-traverse

Check out the [performance discussion][gix-traverse-performance] as well.

* **trees**
  * [x] nested traversal
* **commits**
  * [x] ancestor graph traversal similar to `git revlog`
  * [ ] (performance) stop descending hidden ancestry early instead of prepainting it all
  * [ ] `commitgraph` support
* [x] API documentation
    * [ ] Examples

[gix-traverse-performance]: https://github.com/GitoxideLabs/gitoxide/discussions/76

### gix-shallow

A utility crate with types and functionality related to shallow-file handling.

### gix-url
* As documented here: https://www.git-scm.com/docs/git-clone#_git_urls
* **parse**
    * [x] ssh URLs and SCP like syntax
    * [x] file, git, and SSH
    * [x] paths (OS paths, without need for UTF-8)
* [x] username expansion for ssh and git urls
* [x] convert URL to string
* [x] API documentation
    * [x] Some examples

### gix-packetline
* [PKT-Line](https://github.com/git/git/blob/master/Documentation/technical/protocol-common.txt#L52:L52)
* [x] encode
* [x] decode (zero-copy)
* [x] [error line](https://github.com/git/git/blob/master/Documentation/technical/pack-protocol.txt#L28:L28)
* [x] [V2 additions](https://github.com/git/git/blob/master/Documentation/technical/protocol-v2.txt#L35:L36)
* [x] [sideband mode](https://github.com/git/git/blob/master/Documentation/technical/pack-protocol.txt#L467:L467)
* [x] `Read` from packet line with (optional) progress support via sidebands
* [x] `Write` with built-in packet line encoding
* [x] `async` support
* [x] API documentation
    * [x] Some examples

### gix-transport
* No matter what we do here, timeouts must be supported to prevent hanging forever and to make interrupts destructor-safe.
* **client**
    * [x] general purpose `connect(…)` for clients
        * [x] _file://_ launches service application
        * [ ] _file://_ without launching `git-upload-pack` / `git-receive-pack`
        * [x] _ssh://_ launches service application in a remote shell using _ssh_
        * [ ] _ssh://_ without an external `ssh` binary
        * [x] _git://_ establishes a tcp connection to a git daemon
        * [x] _http(s)://_ establishes connections to web server
            * [x] via `curl` (blocking only)
            * [x] via `reqwest` (blocking only)
        * [ ] pass context for scheme specific configuration, like timeouts
    * [x] git://<service>
        * [x] V1 handshake
            * [x] send values + receive data with sidebands
            * [ ] ~~support for receiving 'shallow' refs in case the remote repository is shallow itself (I presume)~~
                * Since V2 doesn't seem to support that, let's skip this until there is an actual need. No completionist :D
        * [x] V2 handshake
            * [x] send command request, receive response with sideband support
    * [x] http(s)://<service>
        * [x] set identity for basic authentication
        * [x] V1 handshake
            * [x] send values + receive data with sidebands
        * [x] V2 handshake
            * [x] send command request, receive response with sideband support
        * [ ] ~~'dumb'~~ - _we opt out using this protocol seems too slow to be useful, unless it downloads entire packs for clones?_
    * [x] authentication failures are communicated by io::ErrorKind::PermissionDenied, allowing other layers to retry with authentication
    * [x] `async` support
* **server**
    * [ ] general purpose `accept(…)` for servers
* [x] API documentation
    * [ ] Some examples

### gix-ssh

Provide a native SSH transport and authentication backend so `gix` users can ship a self-contained client binary.

* [ ] native SSH transport without invoking external `ssh`
* [ ] host key verification
* [ ] ssh-config parsing
* [ ] agent, key, password and askpass authentication

#### Advanced HTTP transport features

| **feature** | **curl** | **reqwest** |
|-------------|----------|-------------|
|      01     |          |             |
|      02     |     X    |             |
|      03     |          |      X      |
|      04     |     X    |             |
|      05     |          |             |

* **01** -> async
* **02** -> proxy support
* **03** -> custom request configuration via fn(request)
* **04** -> proxy authentication
* **05** -> [reauthentication after redirect](https://github.com/git/git/blob/eea7033409a0ed713c78437fc76486983d211e25/http.c#L1931)

### gix-protocol
* _abstract over protocol versions to allow delegates to deal only with a single way of doing things_
* [x] **credentials**
    * [x] via gix-credentials
    * [ ] via pure Rust implementation if no git is installed
* [x] handshake
    * parse initial response of V1 and V2 servers
* [x] ls-refs
    * [x] parse V1 refs as provided during handshake
    * [x] parse V2 refs
    * [ ] handle empty refs, AKA PKT-LINE(zero-id SP "capabilities^{}" NUL capability-list)
* [x] fetch
    * [x] detailed progress
    * [x] control credentials provider to fill, approve and reject
    * [x] initialize and validate command arguments and features sanely
    * [x] abort early for ls-remote capabilities
    * [x] packfile negotiation
        * [x] delegate can support for all fetch features, including shallow, deepen, etc.
        * [x] receive parsed shallow refs
* [x] push
    * [x] send-pack / receive-pack client plumbing
    * [x] report-status, sideband, delete-refs, push-options and atomic pushes
    * [x] object-format negotiation
    * [ ] `shallow` lines of shallow repositories, push certificates and push negotiation
* [ ] upload-pack / receive-pack server plumbing for in-process transports
* [ ] bundle-uri protocol integration
* [ ] remote helper protocol and integration
* [x] API documentation
    * [ ] Some examples

### gix-attributes
* [x] parse `.gitattribute` files
* [ ] an attributes stack for matching paths to their attributes, with support for built-in `binary` macro for `-text -diff -merge`

### gix-ignore
* [x] parse `.gitignore` files
* [x] an attributes stack for checking if paths are excluded

### gix-quote
* **ansi-c**
  * [x] quote
  * [ ] unquote

### gix-mailmap
* [x] parsing
* [x] lookup and mapping of author names

### gix-path
* [x] transformations to and from bytes
* [x] conversions between different platforms
* [x] virtual canonicalization for more concise paths via `absolutize()`
* [x] more flexible canonicalization with symlink resolution for paths which are partially virtual via `realpath()`
* **spec**
    * [ ] parse
    * [ ] check for match

### gix-pathspec
* [x] parse single
* [ ] parse file line by line (with or without quoting, NUL and LF/CRLF line separation) (see `--pathspec-from-file` and `--pathspec-file-nul`)
* [x] matching of paths with git-attributes support
* [ ] programmatic creation of pathspecs
* [ ] `TryIntoPathspec` trait to parse strings or accept ready-made pathspecs as well, for use in APIs

### gix-refspec
* [x] parse
* [x] matching of references and object names
    * [x] for fetch
    * [x] for push

### gix-command
* [x] execute commands directly
* [x] execute commands with `sh`
* [ ] support for `GIT_EXEC_PATH` environment variable with `gix-sec` filter

### gix-prompt
* [x] open prompts for usernames for example
* [x] secure prompts for password
* [x] use `askpass` program if available
* [ ] signal handling (resetting and restoring terminal settings)
* [ ] windows prompts for `cmd.exe` and mingw terminals

### gix-note

A mechanism to associate metadata with any object, and keep revisions of it using git itself.

* [x] CRUD for git notes

### gix-negotiate
* **algorithms**
  - [x] `noop`
  - [x] `consecutive`
  - [x] `skipping`

### gix-fetchhead
* [ ] parse [`FETCH_HEAD`](https://git-scm.com/docs/gitrepository-layout) information back entirely
* [ ] write typical fetch-head lines

### gix-discover

* [x] check if a git directory is a git repository
* [x] find a git repository by searching upward
   * [x] define ceilings that should not be surpassed
   * [x] prevent crossing file-systems (non-windows only)
* [x] handle linked worktrees
* [x] a way to handle [`safe.directory`](https://git-scm.com/docs/git-config#Documentation/git-config.txt-safedirectory)
     - this crate reads no configuration and only checks ownership, while `gix` reads `safe.directory` from protected configuration and matches it like Git when discovering and opening repositories.

### gix-date
* [x] parse git dates
* [x] serialize `Time`

### gix-error

A basic crate for comon error types and utilities, changed as needed to replace `thiserror`.

### gix-credentials
* [x] launch git credentials helpers with a given action
  - [x] built-in `git credential` program
  - [x] as scripts
  - [x] as absolute paths to programs with optional arguments
  - [x] program name with optional arguments, run as the program `git-credential-<name>` found in `GIT_EXEC_PATH`, Git's
    program directories and `PATH`, or as `git credential-<name>` if it isn't found there
  - [x] `store`, Git's builtin `credential-store`, in this process
  - [ ] `cache`, Git's builtin `credential-cache`, which still runs as `git credential-cache`
* [x] `helper::main()` for easy custom credential helper programs written in Rust
* [ ] (correctness/security) select helpers against rewritten or redirected URLs
  - If a remote URL is rewritten via [`url.<base>.insteadOf|pushInsteadOf`](https://git-scm.com/docs/git-config#Documentation/git-config.txt-urlltbasegtinsteadOf), or an HTTP request is redirected to another host,
    helper matching should use the effective URL that is actually contacted, not only the original URL.
* [ ] support pure-Rust SSH authentication backends

### gix-hook

Provide discovery and execution of Git hooks for client and receive-side workflows.

* [x] discover hooks in `$GIT_DIR/hooks` and [`core.hooksPath`](https://git-scm.com/docs/git-config#Documentation/git-config.txt-corehooksPath)
* [x] hooks of the configuration, `hook.<name>.command` and `hook.<name>.event`, in the order that `git hook list` shows
    * [ ] run them in parallel as `hook.jobs` allows
* [x] execute hooks with Git-compatible cwd, env, argv and stdin
* [x] client-side hooks for commit, checkout, rebase, merge and push
    * [ ] `git am`
* [x] [`reference-transaction`](https://git-scm.com/docs/githooks#_reference_transaction)
* [ ] receive-side hooks
* [ ] [quarantine](https://git-scm.com/docs/git-receive-pack#_quarantine_environment)-aware hook execution

### gix-filter

Provide base-implementations for dealing with smudge and clean filters as well as filter processes, facilitating their development.

* [ ] clean filter base
* [ ] smudge filter base
* [ ] filter process base

### gix-sec

Provides a trust model to share across gitoxide crates. It helps configuring how to interact with external processes, among other things.

* [x] decide whether paths are owned by the current user like Git: on Unix with `SUDO_UID` for `root`, on Windows with the Administrators group, network shares and file systems that record no owner
* **integrations**
   * [x] gix-config
   * [x] gix

### gix-rebase
* [x] plan a rebase as `git rebase` does: the commits it replays and where, as a todo list of `gix-sequencer`
    * [x] [`--onto`, `--keep-base`, `--fork-point`, `--root`, `--rebase-merges`](https://git-scm.com/docs/git-rebase)
    * [x] `--autosquash`, `--update-refs` and `--exec`, without the commits that are already upstream
    * [x] whether a rebase can fast-forward
* [x] obtain rebase status, through the state that `gix-sequencer` reads
* [x] drive a rebase operation, which `gix` does with `Repository::rebase()`
    * [ ] apply backend
    * [x] merge backend
    * [x] hook integration
    * [ ] [autostash](https://git-scm.com/docs/git-rebase#Documentation/git-rebase.txt---autostash) and [rerere](https://git-scm.com/docs/git-rerere)

### gix-cherry-pick

Provide plumbing for [`git cherry-pick`](https://git-scm.com/docs/git-cherry-pick) style workflows, including single-pick
and multi-commit sequences.

* [ ] create and apply cherry-pick sequences
* [ ] support `--continue`, `--skip`, `--abort` and `--quit`
* [ ] support `--no-commit` and merge-commit parent selection
* [ ] integrate hooks, rerere and reflog messages

### gix-bisect

Provide plumbing for [`git bisect`](https://git-scm.com/docs/git-bisect) / binary-search workflows over commit history.

* [ ] obtain and persist bisect state
* [ ] choose next candidates using include/exclude aware revision traversal
* [ ] support `good` / `bad` / `skip`, log / replay and reset flows
* [ ] integrate with checkout / reset orchestration

### gix-stash

Provide plumbing for [`git stash`](https://git-scm.com/docs/git-stash) style workflows.

* [ ] create stash entries for worktree, index and optionally untracked changes
* [ ] list, show, drop and branch from stash entries
* [ ] apply and pop stash entries with rerere and conflict handling
* [ ] support [autostash](https://git-scm.com/docs/git-rebase#Documentation/git-rebase.txt---autostash) integration for rebase-like workflows

### gix-apply

Provide plumbing for [`git apply`](https://git-scm.com/docs/git-apply) and the patch-application parts reused by
[`git am`](https://git-scm.com/docs/git-am), [`git rebase`](https://git-scm.com/docs/git-rebase) and stash application.

* [ ] parse and apply textual and binary patches
* [ ] support `git apply` compatible whitespace and path handling
* [ ] support 3-way fallback where applicable
* [ ] expose reusable patch application primitives for sequencer-based workflows

### gix-mailbox

Provide ingestion for email-based patch series as used by [`git am`](https://git-scm.com/docs/git-am), separating
mailbox parsing from patch application.

* [ ] split mailbox input similar to [`git mailsplit`](https://git-scm.com/docs/git-mailsplit)
* [ ] extract commit message, author, subject prefix and patch payload similar to [`git mailinfo`](https://git-scm.com/docs/git-mailinfo)
* [ ] support common `mbox` variants and metadata normalization needed by `git am`
* [ ] expose parsed messages and patches to `gix-sequencer`, `gix-apply` and higher-level workflow orchestration

### gix-sequencer

Handle human-aided operations which cannot be completed in one command invocation.

* [x] parse and write todo lists as Git does, with the help that Git adds and `rebase.missingCommitsCheck`
* [x] read and write the state of rebases in `.git/rebase-merge` and of cherry-pick and revert sequences in `.git/sequencer`
* [x] shared state machine with `continue`, `skip`, `abort` and `quit`, which tells the caller what to commit and reset
* [ ] cherry-pick and revert sequences
* [ ] mailbox apply / `git am` sequence support
    * [ ] consume parsed mailbox messages from `gix-mailbox`
* [x] common reflog messages and state refs like [`CHERRY_PICK_HEAD`, `REVERT_HEAD`, `REBASE_HEAD`, `ORIG_HEAD`](https://git-scm.com/docs/gitrevisions), as reference edits that the caller applies
    * [ ] bisect refs

### gix-rerere

Record and reuse conflict resolutions across mergy workflows.

* [ ] record and reuse conflict resolutions
* [ ] manage [`rr-cache`](https://git-scm.com/docs/git-rerere)
* [ ] autoupdate for merge, rebase, cherry-pick, revert, am and stash apply

### gix-lfs

Implement git large file support using the process protocol and make it flexible enough to handle a variety of cases.
Make it the best-performing implementation and the most convenient one.

Definitely optimize for performance and see how we fare compared to [oxen](https://github.com/Oxen-AI/oxen-release/blob/main/Performance.md).
Right now, `git lfs` is 40x slower, due to sequential uploads and lack of fast compression. It seems this can be greatly improved to get
close to 6min for 200k images (1.4GB). GitHub seems to cap upload speeds to 100kb/s, one major reason it's so slow, and it can only do
it sequentially as `git-lfs` doesn't use the new `filter-process` protocol which would allow parallelization.
Oxen uses the XXH3 (30gb/s) which greatly outperforms SHA1 - however, it doesn't look like the hash is necessarily the bottleneck in typical benchmarks.

### gix-glob
* [x] parse pattern
* [x] a type for pattern matching of paths and non-paths, optionally case-insensitively.

### gix-status
* [x] differences between index and worktree to turn index into worktree
    - [x] rename tracking
    - [x] untracked files
    - [ ] support for fs-monitor for modification checks
* [x] differences between index and index to learn what changed
    - [x] rename tracking
* [ ] sparse-index and split-index aware status acceleration

### gix-worktree-state
* handle the working **tree/checkout**
    - [x] checkout an index of files, executables and symlinks just as fast as git
        - [x] forbid symlinks in directories
        - [ ] handle submodules
        - [ ] handle sparse directories
        - [ ] handle sparse index
        - [x] linear scaling with multi-threading up to IO saturation
    - supported attributes to affect working tree and index contents
        - [x] eol
        - [x] working-tree-encoding
        - …more
    - **filtering**
        - [x] `text`
        - [x] `ident`
        - [x] filter processes
        - [x] single-invocation clean/smudge filters
* [ ] apply tree and index changes for **reset**, **switch**, **restore** and stash workflows
    * [ ] switch an index and its worktree from one tree to another as `git read-tree -m -u` does for `git switch` and
      `git checkout`, with `switch()` behind the `switch` feature
        * [x] check each path that the trees change with git's two-way merge rules, keeping the staged changes that the
          new tree agrees with
        * [x] refuse to lose changes or untracked files, listing the paths in the groups of git's messages
        * [x] remove the files of deleted entries with the directories that they leave empty, and check out added and
          changed entries
        * [x] give the index a cache tree that is valid for the directories whose trees the object database has
        * [ ] `--merge`
        * [ ] `--recurse-submodules`
        * [ ] sparse checkouts and sparse indices
    * [ ] reset an index and its worktree to a tree as `git reset` does, with `reset()` and `reset::mixed()` behind the
      `reset` feature
        * [x] `--hard`, `--merge` and `--keep` with git's one-way and two-way merge rules, refusing the paths that git
          refuses with the sentences of its plumbing messages
        * [x] `--mixed` and `git reset <tree-ish> -- <pathspec>` for the paths that a pathspec selects
        * [ ] record the stages of the conflicts that a mixed reset resolves as resolve-undo information
        * [ ] sparse checkouts and sparse indices
    * [ ] restore and stash
* access to per-path information, like `.gitignore` and `.gitattributes` in a manner well suited for efficient lookups
    * [x] _exclude_ information
    * [x] attributes

### gix-worktree
* [x] A stack to to efficiently generate attribute lists for matching paths against.
* [x] Transactionally prepare linked-worktree administration and roll it back on failure.

### gix-revision
* [x] `describe()` (similar to `git name-rev`)
* [x] merge-base
* [x] merge-base octopus
* parse specifications
    * [x] parsing and navigation
    * [x] revision ranges
    * [ ] full date parsing support (depends on `gix-date`)

### gix-revwalk
* [x] primitives to help with graph traversal, along with commit-graph acceleration.

### gix-submodule
* [x] read `.gitmodule` files, access all their fields, and apply overrides
* [x] check if a submodule is 'active'
* [ ] CRUD for submodules
* [ ] try to handle with all the nifty interactions and be a little more comfortable than what git offers, lay a foundation for smarter git submodules.

### gix-bitmap

A plumbing crate with shared functionality regarding EWAH compressed bitmaps, as well as other kinds of bitmap implementations.

* **EWAH**
  * `Array` type to read and write bits
     * [x] execute closure for each `true` bit
  * [x] decode on-disk representation
  * [ ] encode on-disk representation

### gix-dir

A git directory walk.

* [x] list untracked files
* [x] list ignored files
* [x] collapsing of untracked and ignored directories
* [x] pathspec based filtering
* [ ] multi-threaded initialization of icase hash table is always used to accelerate index lookups, even if ignoreCase = false for performance
* [ ] special handling of submodules (for now, submodules or nested repositories are detected, but they can't be walked into naturally)
* [ ] accelerated walk with `untracked`-cache (as provided by `UNTR` extension of `gix_index::File`)

### gix-index

The git staging area.

* read
  * [x] V2 - the default, including long-paths support
  * [x] V3 - extended flags
  * [x] V4 - delta-compression for paths
  * [ ] TODO(perf): multi-threaded implementation should boost performance, spends most time in storing paths, has barely any benefit right now.
  * optional threading
    * [x] concurrent loading of index extensions
    * [x] threaded entry reading
  * extensions
    * [x] TREE for speeding up tree generation
    * [x] REUC resolving undo
    * [x] UNTR untracked cache
    * [x] FSMN file system monitor cache V1 and V2
    * [x] EOIE end of index entry
    * [x] IEOT index entry offset table
    * [x] 'link' base indices to take information from, split index
    * [x] 'sdir' [sparse directory entries](https://github.blog/2021-08-16-highlights-from-git-2-33/) - marker
  * [x] verification of entries and extensions as well as checksum
  * [ ] expand sparse directory entries using information of the tree itself
* write
  * [x] V2
  * [x] V3 - extension bits
  * [ ] V4
  * extensions
      * [x] TREE
      * [ ] REUC
      * [ ] UNTR
      * [ ] FSMN
      * [x] EOIE
      * [x] 'sdir'
      * [ ] 'link'
          - **note** that we currently **dissolve** any shared index we read so when writing this extension is removed.
* `stat` update
    * [ ] optional threaded `stat` based on thread_cost (aka preload)
* [x] handling of `.gitignore` and system file exclude configuration
* [x] lookups that ignore the case
    * [ ] multi-threaded lookup table generation with the same algorithm as the one used by Git
    * [ ] expand sparse folders (don't know how this relates to traversals right now)
* [x] write the trees of the entries as `git write-tree` does, along with their cache tree
    * [x] keep the trees of directories whose nodes in the cache tree are valid
    * [x] leave out entries that were added with intent to add, and use the trees that sparse directory entries record
    * [x] refuse unmerged entries and paths that are both a file and a directory, as git does
    * [x] `--missing-ok`
    * [ ] `--prefix`
* [x] repair the cache tree without writing objects, as git does after a checkout or a merge
* maintain extensions when altering the cache
    * [x] TREE for speeding up tree generation
        - **note** that the methods of the index that add, change or remove entries don't do this on their own: their callers invalidate the cache tree along the path of each such entry, as git does whenever it changes the index.
    * [ ] REUC resolving undo
    * [ ] UNTR untracked cache
    * [ ] FSMN file system monitor cache V1 and V2
    * [ ] EOIE end of index entry
    * [ ] IEOT index entry offset table
    * [ ] 'link' base indices to take information from, split index
    * [ ] 'sdir' sparse directory entries
* [ ] add and remove entries
* [x] API documentation
    * [ ] Some examples

### gix-commitgraph

* [x] read access
    * [x] Graph lookup of commit information to obtain timestamps, generation and parents, and extra edges
    * [ ] [Corrected generation dates](https://github.com/git/git/commit/e8b63005c48696a26f976f5f9b0ccaf1983e439d), which so far only the writer reads, for the layers below a new one
    * [ ] Bloom filter index
    * [ ] Bloom filter data
* [x] write a layer as `git commit-graph write --reachable --split` does, byte for byte, merging layers as Git does with `--size-multiple` and `--max-commits`
    * [ ] changed-path Bloom filters, which Git writes when the newest layer has them
    * [ ] a whole `info/commit-graph` file, as without `--split`, and `--split=replace`, `--split=no-merge` and `--expire-time`
* [x] API documentation
    * [ ] Some examples

### gix-tempfile

See its [README.md](gix-tempfile/README.md).

### gix-lock

See its [README.md](gix-lock/README.md).

### gix-config-value
* **parse**
    * [x] boolean
    * [x] integer
    * [x] color
       * [ ] ANSI code output for terminal colors
    * [x] path (incl. resolution)
    * [ ] date
    * [ ] [permission][https://github.com/git/git/blob/71a8fab31b70c417e8f5b5f716581f89955a7082/setup.c#L1526:L1526]

### gix-config
* [x] read
    * zero-copy parsing with event emission
    * all config values as per the `gix-config-value` crate
    * **includeIf**
      * [x] `gitdir`,  `gitdir/i`, and `onbranch`
      * [x] `hasconfig:remote.*.url`
* [x] access values and sections by name and sub-section
* [x] edit configuration in memory, non-destructively
    * cross-platform newline handling
* [x] write files back for lossless round-trips.
    * keep comments and whitespace, and only change lines that are affected by actual changes, to allow truly non-destructive editing
* [x] cascaded loading of various configuration files into one
    * [x] load from environment variables
    * [x] load from well-known sources for global configuration
    * [x] load repository configuration with all known sources
* [ ] auto-refresh loaded snapshots when files changed on disk
* [ ] helpers for normalized URL matching as used by remote and HTTP configuration
    * Needed so configuration like [`http.<url>.*`](https://git-scm.com/docs/git-config#Documentation/git-config.txt-httplturlgt) or
      [`credential.<url>.*`](https://git-scm.com/docs/git-config#Documentation/git-config.txt-credentiallturlgt) can be matched after
      normalizing scheme, host, port and path in the same way Git does.
* [x] API documentation
    * [x] Some examples

### gix-worktree-stream

* [x] encode git-tree as stream of bytes (with large file support and actual streaming)
* [x] produce a stream of entries
* [x] add custom entries to the stream
* [x] respect `export-ignore` git attribute
* [x] apply standard worktree conversion to simulate an actual checkout
* [ ] support for submodule inclusion
* [x] API documentation
    * [ ] Some examples

### gix-archive

* [x] `write_to()` for creating an archive with various container formats
    * [x] `tar` and `tar.gz`
    * [x] `zip`
* [x] add prefix and modification date
* [ ] API documentation
    * [ ] Some examples

### gix-bundle
* [x] read and write v2 and v3 headers, with the `object-format` and `filter` capabilities
* [x] verify that a repository has the prerequisites and all objects reachable from them, as `git bundle verify` does
* [ ] extract a branch from a bundle into a repository
    * [x] write the pack into a pack directory, adding the bases that a thin pack lacks, and keep it only if every reference
      is complete, as `git fetch` from a bundle does
    * [ ] update references
    * [ ] filtered bundles
* [ ] create a bundle that provides references to repositories having given commits, as `git bundle create` does
    * [x] select the prerequisites and the objects of the pack as `git rev-list --objects` does, and write the pack,
      copying objects and deltas from existing packs
    * [ ] filtered bundles
* [ ] create a bundle from an archive
   * [ ] respect `export-ignore` and `export-subst`
* [ ] integrate bundle bootstrapping and bundle-uri metadata for clone/fetch
* [x] API documentation
    * [ ] Some examples

### gix-size-proof
* [x] make and check the size proofs of pillar 3 of trust-minimized Git: the SHA-1 or SHA-256 state before the last block of an object
  and the bytes after it, which prove the object's size from its hash
* [x] the caps of pillar 3 on what downloading objects of proven sizes may take: zlib's bound, loose objects, pack entries,
  packs, streams of objects and streams compressed on the connection
* [x] the rules of pillar 3 for the sizes that pack entries and deltas declare
* [x] API documentation
    * [ ] Some examples

### gix-validate
* [x] validate ref names
* [x] validate submodule names
* [x] [validate][tagname-validation] tag names

### gix-fsck
* [x] validate connectivity and find missing objects starting from…
    - [x] commits
    - [x] trees
    - [ ] tags
    - [ ] tree-cache in the `index` or any entry within
* [ ] validate object hashes during connectivity traversal
* [ ] progress reporting and interruptability
* [x] skipList to exclude objects which are known to be broken
* [ ] validate blob hashes (connectivity check
* [ ] identify objects that exist but are not reachable (i.e. what remains after a full graph traversal from all valid starting points)
* [ ] write dangling objects to the `.git/log-found` directory structure
* [x] `strict` mode, to check for tree objects with `g+w` permissions
* [ ] consider reflog entries from `ref` starting points
* [ ] when reporting reachable objects, provide the path through which they are reachable, i.e. ref-log@{3} -> commit -> tree -> path-in-tree
* [ ] limit search to ODB without alternates (default is equivalent to `git fsck --full` due to ODB implementation)
* [ ] all individual [checks available in `git fsck`](https://git-scm.com/docs/git-fsck#_fsck_messages) (*too many to print here*)
    - [x] of commits, tags and trees, and of the `.gitmodules` and `.gitattributes` blobs that trees name, with Git's messages and severities and their `fsck.<id>` configuration
    - [x] with the decisions of Git 2.56, or of Git 2.43 where they differ
    - [ ] of references

### gix-ref
* [ ] Prepare code for arrival of longer hashes like Sha256. It's part of the [V2 proposal][reftable-v2] but should work for loose refs as well.
* **Stores**
  * [ ] disable transactions during [quarantine]
  * [x] namespaces
    * a server-side feature to transparently isolate refs in a single shared repository, allowing all forks to live in the same condensed repository.
  * **loose file**
    * [x] ref validation
    * [x] find single ref by name
    * [x] iterate refs with optional prefix
    * **worktree support**
        * [x] support multiple bases and classify refs
        * [x] support for ref iteration merging common and private refs seamlessly.
        * [x] avoid packing refs which are worktree private
    * ~~symbolic ref support, using symbolic links~~
        * This is a legacy feature which is not in use anymore.
    * **transactions**
      * [x] delete, create or update single ref or multiple refs while handling the _reflog_
      * [x] set any valid ref value (not just object ids)
      * [x] reflog changes can be entirely disabled (i.e. for bare repos)
      * [ ] rename or copy references
      * [x] transparent handling of packed-refs during deletion
      * [x] writing loose refs into packed-refs and optionally delete them
      * [ ] initial transaction optimization (a faster way to create clones with a lot of refs)
    * **log**
      * [x] forward iteration
      * [x] backward iteration
      * [ ] expire
    * **ref**
      * [x] peel to id
    * **packed**
      * [x] find single ref by name
      * [x] iterate refs with optional prefix
      * [x] handle unsorted packed refs and those without a header
  * [ ] **[reftable][reftable-spec]**,
    * see [here for a Go/C implementation][reftable-impl]
* [x] API documentation
    * [ ] Some examples

### gix-reftable

Provide a reftable backend for refs and reflogs as part of Git 3.0 compatibility.

* [ ] read and write reftable stacks
* [ ] transactions and reflogs
* [ ] compaction and table management
* [ ] backend selection and migration between `files` and `reftable`

[reftable-spec]: https://github.com/eclipse/jgit/blob/master/Documentation/technical/reftable.md
[reftable-impl]: https://github.com/google/reftable
[reftable-v2]: https://github.com/google/reftable/blob/master/reftable-v2-proposal.md
[quarantine]: https://github.com/git/git/blob/master/Documentation/git-receive-pack.txt#L223:L223


### gix-parallel
* Shared ownership and mutation primitives switch between `Rc`/`RefCell` and `Arc`/locks.
* **parallel** feature toggle
    * _When on…_
        * `in_parallel`
        * `join`
    * _When off all functions execute serially_
* [x] API documentation

### gix-tui
* _a terminal user interface seeking to replace and improve on `tig`_
* Can display complex history in novel ways to make them graspable. Maybe [this post] can be an inspiration.

### gix-tix

A re-implementation of a minimal `tig` like UI that aims to be fast and to the point.

[tagname-validation]: https://github.com/git/git/blob/master/Documentation/technical/protocol-common.txt#L23:L23
[this post]: http://blog.danieljanus.pl/2021/07/01/commit-groups/
