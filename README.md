# Buildshed

**Keep the source. Lose the build.** Buildshed prepares source trees for archival.
It deletes rebuildable build outputs and stale Git worktrees, and can compress
large files with zstd. `restore` unpacks them again and says what to rebuild. It
runs on Linux, macOS and Windows.

## Quick start

```sh
cargo install --locked buildshed   # needs Rust and a C compiler
buildshed ~/projects               # preview; changes nothing
buildshed clean ~/projects         # preview, confirm, then delete
```

[CI builds](.github/workflows/native.yml) also produce standalone executables.

A real session on a small Git repository:

```console
$ buildshed projects
CANDIDATE   209.8 MiB  "api/target"  [cargo build [--release]]
REVIEW      114.4 MiB  "logs/server.log"  [large file]
CANDIDATE    90.6 MiB  "web/node_modules"  [npm ci]
CANDIDATE    24.7 MiB  "ml/.venv"  [recreate the virtualenv and install the project's declared dependencies]
CANDIDATE     2.9 MiB  "ml/__pycache__"  [rebuild this directory from its Python source files]
WORKTREE        366 B  ".worktrees/old-experiment"  [old-experiment]
5 candidates, 328.0 MiB
1 protected (use -v to list)
$ buildshed clean projects
...same preview...
Delete 5 outputs (328.0 MiB)? [y/N] y
DELETED         366 B  ".worktrees/old-experiment"
DELETED     209.8 MiB  "api/target"
DELETED      24.7 MiB  "ml/.venv"
DELETED       2.9 MiB  "ml/__pycache__"
DELETED      90.6 MiB  "web/node_modules"
Deleted 5 outputs (328.0 MiB).
```

The protected entry was `sdk/`, which holds a `.buildshedkeep` file. The hint in
brackets says how to rebuild each output. Sizes are logical bytes, largest first.
Outputs written in the last 7 days are kept and counted in the summary, for
example `2 modified within 7d (use --older-than 0 to include)`.

When more than three outputs under 1 MiB share a hint, they share one row:

```console
CANDIDATE    17.3 MiB  347 small outputs like "flask/tests/__pycache__"  [rebuild this directory from its Python source files]
459 candidates, 7.1 GiB
413 grouped (use -v to list)
```

## What it finds

| Area | Examples |
|---|---|
| Rust, Go, PHP | Cargo `target/`, Go programs and `vendor/`, Composer `vendor/` |
| JavaScript | `node_modules/` of npm, pnpm, Yarn, Bun and Deno, builds and caches of Next.js, Nuxt, Vite, Storybook, Turborepo and others |
| Python | Virtualenvs, `__pycache__/`, pytest, mypy and Ruff caches, tox and nox environments |
| JVM and .NET | Maven, Gradle and sbt builds, .NET `bin/` and `obj/` |
| C and C++ | CMake and Meson build directories, object files beside their source |
| Apps and games | Flutter, Xcode, CocoaPods, Unity, Godot |
| Other languages | Clojure, Dart, Elixir, Elm, Erlang, Fortran, Gleam, Haskell, Julia, Lean, OCaml, PureScript, R, ReScript, Ruby, Swift, Zig |
| Other tools | Bazel, Buck2, Terraform, AWS CDK, Sphinx, Pixi, Snakemake, vcpkg, PlatformIO, ESP-IDF and more |
| Toolchains in a project | Exact releases of Rust, Lean and Gradle, and VS Code downloaded for extension tests |
| Git | Clean, branch-backed linked worktrees, including ones outside the scan root when it contains their owning repository |

Each rule needs what the tool itself writes, and usually a project manifest, not
just a directory name. See [build outputs and evidence by tool](docs/build-caches.md) for the
full list and the `--only` names.

An output goes as a whole, with any results a tool keeps in it: Criterion baselines in
`target/`, or test logs and installed files in a CMake or Meson `build/`. Move those
out first, or keep the whole output with a `.buildshedkeep`.

## How it decides

```mermaid
flowchart TD
    A["Walk DIR"] --> B{"Manifest and markers match a rule?"}
    B -- no --> X["Ignore"]
    B -- yes --> C{"In Git: ignored and untracked?"}
    C -- no --> P["PROTECTED"]
    C -- yes --> D{"Free of .buildshedkeep?"}
    D -- no --> P
    D -- yes --> E{"Unmodified for --older-than?"}
    E -- no --> P
    E -- yes --> F["Preview: CANDIDATE / WORKTREE"]
    F --> G{"Confirm [y/N] or --yes"}
    G -- no --> N["Nothing changed"]
    G -- yes --> H{"Revalidate each path"}
    H -- still safe --> I["Delete"]
    H -- changed --> S["Stop with an error"]
```

- **Evidence, not names.** Configured output paths say where to look, not what to
  delete. Buildshed never runs build scripts.
- **Git decides ownership.** Inside a repository, an output must be ignored
  and untracked: the directory itself, or every entry in it, as with `*.pyc`.
  Outputs in checkouts of other version control systems, such as Mercurial, Subversion
  or Jujutsu, stay. CVS is not recognized.
- **`.buildshedkeep` wins.** An empty `.buildshedkeep`, in any letter case, protects
  its directory and everything below. A marker inside a candidate protects the
  whole candidate.
- **Age gate.** Anything modified within `--older-than` (default `7d`) stays.
- **Unreadable is not empty.** A directory below `DIR` that cannot be listed stays, and
  so does an output that contains one; the scan goes on.
- **Bundles and installed packages are not searched.** Nothing inside a macOS or iOS
  bundle (`.app`, `.framework` and the like, with an `Info.plist`) is cleaned,
  reviewed or compressed. A virtualenv, Conda environment, Go module cache or `node_modules`
  that is not itself a candidate is not searched for outputs either, except for tool caches
  such as webpack's and Vite's in `node_modules`. An output that contains a built bundle, such as
  `target/`, is still removed whole.
- **Revalidation.** `clean` checks each path again right before deleting it and
  stops at the first failure. Up to 16 small outputs share one reading of the Git
  index. This is not atomic: stop active builds first.

### Worktrees and submodules

Linked worktrees count only when `DIR` contains the repository that owns them, so
scanning one worktree never touches its siblings.

- A stale worktree is offered as `WORKTREE`, even outside `DIR`. Dirty, locked,
  detached and current ones stay, as `-v` lists them, and an ignored file counts as
  dirty. Removing a worktree keeps its branch.
- A worktree inside `DIR` that stays is scanned like any other project, by its own
  index and ignore rules, unless it is locked.
- Submodules, locked worktrees and worktrees of a repository outside `DIR` are not
  entered. Scan them directly, for example `buildshed clean repo/sub`.

## Reading the preview

| Label | Meaning |
|---|---|
| `CANDIDATE` | Recognized output that `clean` deletes. The hint shows how to rebuild it. |
| `WORKTREE` | Stale linked worktree. Removal keeps its branch. |
| `PROTECTED` | Kept, with the first reason, such as `[keep marker]`, `[application bundle]`, `[unreadable]` or `[separate Git checkout; scan it directly]`. Listed with `-v`; otherwise only counted. |
| `REVIEW` | Informational only: a file at or above `--large` (default 50 MiB), or one that looks generated, such as `.DS_Store`. With `--compress`, the reason says why a large file stays, such as `[its .zst would not be ignored by Git]`; smaller files stay without a row. |
| `COMPRESS` | With `--compress`: `clean` archives this file. More than three files under 50 MiB share one row. |
| `PACK` | With `--compress`: `clean` packs the loose objects of this Git repository. |

During `clean`, `DELETED`, `COMPRESSED` and `PACKED` lines report each change.

## Common tasks

| Goal | Command |
|---|---|
| Preview the current directory | `buildshed` |
| List every small output, and protected paths with their reasons | `buildshed ~/projects -v` |
| Only Cargo and Node outputs | `buildshed clean ~/projects --only cargo,node` |
| Preview the fewest outputs totaling at least 5 GiB | `buildshed ~/projects --reclaim 5GiB` |
| Include fresh outputs (default skips the last 7 days) | `buildshed ~/projects --older-than 0` |
| Use a shorter or longer cutoff | `buildshed clean ~/projects --older-than 2w` |
| Delete one path from the preview (relative or absolute; case must match) | `buildshed clean ~/projects --candidate api/target` |
| Skip the prompt (required without a terminal) | `buildshed clean ~/projects --yes` |
| Stream JSON Lines for scripts | `buildshed ~/projects --json`, `buildshed clean ~/projects --yes --json` |
| Review files of 1 GiB or more | `buildshed ~/projects --large 1GiB` |
| Compress files of 1 MiB or more with zstd (level 1–10, default 3) | `buildshed clean ~/projects --compress=7` |
| Unpack what `clean` compressed and list what to rebuild | `buildshed restore ~/projects` |
| Restore only one project of a cleaned directory | `buildshed restore ~/projects/api` |
| Test every archive without unpacking it, such as after a copy | `buildshed restore --check ~/projects` |
| Unpack single archives beside themselves | `buildshed unpack logs/*.zst` |
| Print a shell completion script (bash, zsh, fish, …) | `buildshed completions zsh` |

`--reclaim SIZE` works for both preview and `clean`. It takes the largest
eligible outputs first, then the smallest one that covers the remaining
bytes. Ties go by path. For example, with 8, 6 and 2 GiB outputs, a 10 GiB
goal selects 8 and 2. If the goal is out of reach, the command fails before
cleanup. The goal counts logical bytes; actual free space can differ, for
example with hard links. Worktrees are excluded unless named in `--only`.
This mode skips file review and conflicts with `--large`, `--compress` and
`--candidate`. `--candidate` and `--compress` cannot be combined either. `--only` limits
what is deleted, not which files are listed or compressed, or which repositories are packed.

`--json` prints one object per line with `"v":1`, ending with a summary:

```console
$ buildshed app --older-than 0 --json
{"v":1,"type":"candidate","path":{"text":"target"},"bytes":5000003,"hint":"cargo build [--release]"}
{"v":1,"type":"summary","candidates":1,"bytes":5000003,"protected":0}
```

`clean --json` needs `--yes`. It prints the same records, then one per change and
a `clean_summary`. After an error, which goes to stderr, there is no summary:

```console
{"v":1,"type":"deleted","path":{"text":"target"},"bytes":5000003}
{"v":1,"type":"clean_summary","deleted":1,"bytes":5000003}
```

The exit status is 0 on success, also if there is nothing to do or you answer no, 1 on
an error and 2 for wrong arguments.

With `--compress`, a file is reported as `compressed` with the bytes `saved`, or as
`not_compressed` if it stays. A repository to pack is a `pack` record with its `bytes` and
`objects`, then `packed` with the bytes `saved`. The summaries do not count it, and one
that Git cannot pack gives a warning on stderr, not an error.

## Compressing and restoring

`clean --compress` replaces each file of 1 MiB or more with a `.zst` beside it (`--large`
sets another size), and `restore` undoes that. It also lists what `clean` deleted, here
in the session from the quick start:

```console
$ buildshed clean projects --compress=7 --yes
COMPRESS    114.4 MiB  "logs/server.log"  [level 7]
0 candidates, 0 B
1 compression candidate, 114.4 MiB
1 protected (use -v to list)
COMPRESSED  114.4 MiB  "logs/server.log"  [saved]
Compressed 1 file (114.4 MiB saved).
$ buildshed restore projects
UNPACK    "logs/server.log"
Unpack 1 file and remove the archives? [y/N] y
UNPACKED  "logs/server.log"
WORKTREE  git -C '/home/me/projects' worktree add -- '/home/me/projects/.worktrees/old-experiment' 'old-experiment'
REBUILD   "api/target"  "cargo build [--release]"  [last made with rustc 1.97.1]
REINSTALL "ml/.venv"  [the versions it had]
          python3.11 -m venv '/home/me/projects/ml/.venv'
          '/home/me/projects/ml/.venv/bin/python' -m pip install --no-deps -r '/home/me/projects/.buildshed/saved/1-ml-.venv.txt'
REBUILD   "web/node_modules"  "npm ci"
1 cache comes back when next used
```

The list is ordered by project. Caches that their tool makes again by itself, such as
`__pycache__/`, are only counted.

For directories with many logs or text data, `--large 64KiB` is worth it: hourly logs went
from 206 to 24 MB, against 202 MB with the default. It also compresses large source files
outside Git, where nothing says which files are source, so look at the preview first.

A file is replaced only if its archive is at least 5% smaller, decodes byte for byte
and keeps its permissions, modification time and extended attributes, such as the
download origin that macOS records. `restore` puts them back. Programs, sparse files
and files with hard links, ACLs or file flags stay; on Windows, so do read-only files
and those with alternate streams. So does a file that a symbolic link in the scan
points to; links from elsewhere dangle until `restore`.

In a Git repository, the file must be ignored. If no rule covers its `.zst`, `clean`
first adds that one path to the repository's local `.git/info/exclude`, as the preview
says; the line stays after `restore`. The file stays if a rule such as `!*.zst` exempts
the archive, or if that exclude file is a link.

Neither the archive nor the unpacked file may be open to more people: where a new file
inherits other access rights (ACLs) from its directory, the original stays. A killed run
can leave `.buildshed-compress-*` files, which previews list as `REVIEW`; delete them
once no buildshed is running.

`--compress` also packs loose Git objects, the files in which Git keeps each new version until
it packs them itself: the last 300 commits of Express went from 42.8 to 1.8 MiB.

```console
PACK         42.8 MiB  ".git"  [6698 loose objects]
PACKED       41.0 MiB  ".git"  [saved]
```

These two sizes are disk space. Every object stays, also those that nothing refers to, such as
a dropped stash, and existing packs are not touched. Git reads the pack as before, so there is
nothing to restore. A repository is packed only if it has 1 MiB of loose objects or more, whatever
`--large` says, no lock, no trace of use within `--older-than`, and enough free space. Submodules,
bare repositories, those that Git refuses because they belong to another user, and those
whose object directory is a link stay as they are.

`clean DIR` first records what it is about to change in `DIR/.buildshed/log.jsonl`,
which Git ignores, and changes nothing if it cannot. `restore DIR` reads that log,
also after the tree has moved.

- **One project.** Without a log of its own, `restore DIR/app` uses the nearest one above, and
  restores only what lies in `app`, plus the worktrees of its repositories. It says which
  log that is, and refuses one that belongs to another user (not checked on Windows).
- **Other logs.** If you cleaned both `DIR/app` and `DIR`, each has a log. `restore` uses one
  and names the others that have something left, as `OTHER LOG` with the command to run. It
  looks up to three levels below `DIR`; deeper logs you have to know of.
- **Installed versions.** A project that asks for `flask` gets another version each year,
  so `clean` first saves what every virtualenv held, and every `node_modules/` that npm
  installed without a lockfile, to `DIR/.buildshed/saved/`. `restore` prints the commands that
  install exactly that. Local and editable Python packages are only comments in the list. More on
  [virtualenvs](docs/python-caches.md#the-versions-it-held) and
  [npm](docs/web-caches.md#an-npm-install-without-a-lockfile).
- **Archives.** An archive is removed once its file is unpacked and on disk. A file
  that exists is never replaced: if its archive exists too, both stay and are listed
  as `KEPT`, and `--check` still tests the archive. An archive that has gained links,
  permissions or attributes the file would not keep stays too. After a problem, such as a
  damaged archive, the rest go on, and `restore` ends with the errors and a non-zero status.
- **Losses.** An archive or a saved list of versions that is gone is listed as `MISSING`, and
  a list that is cut short as `DAMAGED`, also if you answer no.
- **Commands.** `restore` prints commands and never runs them, also if you answer no. They
  come from the log, so read them first if the tree came from someone else. A worktree
  whose path or branch a terminal would not show as it is gets no command. If the
  branch has moved since, the line below names the commit it was at.
- **Worktrees.** Outputs of a removed worktree are listed once it exists again, so
  run `restore` again after adding it. Those cleaned by scanning the worktree itself
  are not: that log went with it.
- **Moved worktrees.** A linked worktree that stayed, such as one with uncommitted changes,
  loses its repository when the tree moves. `restore` then prints the `git worktree repair`
  that connects them again. In a copy it prints none while any part of the original is
  still linked, because the command could take worktrees away from that. `clean` records
  no worktrees if it changes nothing, or leaves them out because of `--only` or `--reclaim`:
  then run `git -C REPOSITORY worktree repair WORKTREE...` yourself.
- `.buildshedkeep` stops `clean`, not `restore`.

`unpack FILE.zst...` unpacks single archives without the log, such as those of one project
copied out of the tree. It never overwrites a file and leaves the archives in place.

## Development

| Task | Command |
|---|---|
| All tests | `cargo test --locked` |
| One ecosystem | `cargo test --locked --test ecosystems terraform::` |
| Format and lint | `cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings` |
| Linux tests from macOS or Windows | `docker run --rm -v "$PWD":/src -w /src -e CARGO_TARGET_DIR=/tmp/target rust:1 cargo test --locked` |
| Benchmark two release builds | `python3 tools/bench.py --baseline OLD --candidate NEW --seed 2027 --rounds 3 --worktrees` |

The benchmark builds seeded fixture trees, runs both binaries in randomized
pairs, and checks that previews, deletion reports and surviving files match.
Run `python3 tools/bench.py --describe` to inspect the fixtures.

For a larger, realistic tree, `S=DIR tools/make_corpus.sh` clones 71 open-source
projects at pinned commits and builds them (macOS, about 20 GB with caches; the
script lists the toolchains it needs).

## Further reading

| Topic | Document |
|---|---|
| Rules and evidence per tool | [docs/build-caches.md](docs/build-caches.md) |
| Virtualenv and pip wheel cache rules | [docs/python-caches.md](docs/python-caches.md) |
| Node and TypeScript caches | [docs/web-caches.md](docs/web-caches.md) |

## License

[MIT](LICENSE)
