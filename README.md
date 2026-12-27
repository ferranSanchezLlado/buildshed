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

Or download a program for Linux, macOS or Windows from the
[releases](https://github.com/ferranSanchezLlado/buildshed/releases).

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
Outputs written in the last 7 days are kept; one line gives their number and total
size. When more than three outputs under 1 MiB share a hint, they share one row.

## What it finds

| Area | Examples |
|---|---|
| Rust, Go, PHP | Cargo `target/`, Go programs and `vendor/`, Composer `vendor/` |
| JavaScript | `node_modules/` of npm, pnpm, Yarn, Bun and Deno, builds and caches of Next.js, Nuxt, Vite, Storybook, Turborepo and others |
| Python | Virtualenvs, Conda environments, `__pycache__/`, pytest, mypy and Ruff caches, tox and nox environments |
| JVM and .NET | Maven, Gradle and sbt builds, .NET `bin/` and `obj/` |
| C and C++ | CMake and Meson build directories, object files beside their source, what Visual C++ and Visual Studio keep between builds |
| Apps and games | Flutter, Xcode, CocoaPods, Unity, Unreal Engine, Godot |
| Other languages | Clojure, Dart, Elixir, Elm, Erlang, Fortran, Gleam, Haskell, Julia, Lean, OCaml, PureScript, R, ReScript, Ruby, Solidity, Swift, Zig |
| Other tools | Bazel, Buck2, Terraform, AWS CDK, Sphinx, Hugo, Pixi, Snakemake, vcpkg, PlatformIO, ESP-IDF, Vivado and more |
| Toolchains in a project | Exact releases of Rust, Lean and Gradle, and VS Code downloaded for extension tests |
| Git | Clean, branch-backed linked worktrees, including ones outside the scan root when it contains their owning repository |

Each rule needs what the tool itself writes, and usually a project manifest, not
just a directory name. The evidence, and the names for `--only`, are listed for
[each tool](docs/build-caches.md), [Python](docs/python-caches.md) and
[Node.js and TypeScript](docs/web-caches.md).

Finished installers stay, such as those of Tauri, Electron, Compose, CPack and .NET, and with
them the output they lie in; of a Cargo `target/`, the intermediate files still go. Any other
output goes as a whole, with test logs, installed files in a CMake or Meson `build/`, and your
own files, unless they [lie at its top and look like yours](#how-it-decides). Move those out
first, or keep the whole output with a `.buildshedkeep`.

## How it decides

- **Evidence, not names.** Configured output paths say where to look, not what to
  delete. Buildshed never runs build scripts.
- **Git decides ownership.** Inside a repository, an output must be ignored
  and untracked: the directory itself, or every entry in it, as with `*.pyc`.
  Outputs in checkouts of other version control systems, such as Mercurial, Subversion
  or Jujutsu, stay. CVS is not recognized.
- **`.buildshedkeep` wins.** An empty `.buildshedkeep`, in any letter case, protects
  its directory and everything below, and any candidate that contains it.
- **Your files at the top of an output keep it.** A text, office or PDF document, a CSV
  file, a notebook or a database directly in a build output, such as
  `cmake-build-debug/input.txt`, or in `node_modules/`, protects all of it. The names that
  CMake, Maven and others write there don't, nor do documents in a website, which has an
  `index.html`. Deeper files are not checked: builds copy such files there themselves.
- **Age gate.** Anything modified within `--older-than` (default `7d`) stays.
- **Unreadable is not empty.** A directory below `DIR` that cannot be listed stays, and
  so does an output that contains one; the scan goes on.
- **Bundles and installed packages are not searched.** Nothing inside a macOS or iOS
  bundle (`.app`, `.framework` and the like, with an `Info.plist`) is cleaned,
  reviewed or compressed. Nor are outputs looked for in a virtualenv, Conda environment,
  Go module cache or `node_modules` that stays, except for tool caches such as webpack's.
- **Checked twice.** `clean` checks each path again right before deleting it and
  stops at the first failure. This is not atomic: stop active builds first.
- **Worktrees.** A stale linked worktree is offered as `WORKTREE` if `DIR` contains the
  repository that owns it, even if the worktree lies outside `DIR`. Its branch is kept.
  Dirty, locked, detached and current ones stay; an ignored file counts as dirty. One that
  stays inside `DIR` is scanned like any other project, unless it is locked. If its outputs
  were all that kept it, the next `clean` offers the worktree.
- **Separate checkouts.** Submodules, locked worktrees and worktrees of a repository
  outside `DIR` are not entered. Scan them directly, for example `buildshed clean repo/sub`.

## Reading the preview

| Label | Meaning |
|---|---|
| `CANDIDATE` | Recognized output that `clean` deletes. |
| `WORKTREE` | Stale linked worktree that `clean` removes. |
| `PROTECTED` | Kept, with the first reason, such as `[contains a project manifest]`. Listed if it holds `--large` or more; `-v` lists all, also recent outputs, with `-` for a size that was not measured. |
| `REVIEW` | Informational only: a file at or above `--large` (default 50 MiB), a directory with that much in it that Git ignores and no rule recognizes, or a file that looks generated, such as `.DS_Store`. With `--compress`, the reason says why a large file stays; smaller files stay without a row. |
| `COMPRESS` | With `--compress`: `clean` archives this file. More than three files under 50 MiB share one row. |
| `PACK` | With `--compress`: `clean` packs the loose objects of this Git repository. |

So the rows also show where space remains after `clean`, but not for large source trees,
`.git`, directories outside Git, submodules and locked worktrees. Of nested ignored
directories, only the outermost has a row, and its size leaves out what has its own, such as a
candidate or a large file. Outputs you marked with `.buildshedkeep` and those that Git tracks
are listed only with `-v`, without a size.

## Common tasks

| Goal | Command |
|---|---|
| List every small output, and protected paths with their reasons | `buildshed ~/projects -v` |
| Only Cargo and Node outputs | `buildshed clean ~/projects --only cargo,node` |
| Preview the fewest outputs totaling at least 5 GiB | `buildshed ~/projects --reclaim 5GiB` |
| Include fresh outputs (default `7d`; `12h` and `2w` work, too) | `buildshed ~/projects --older-than 0` |
| Delete one path from the preview (relative or absolute; case must match) | `buildshed clean ~/projects --candidate api/target` |
| Skip the prompt (required without a terminal) | `buildshed clean ~/projects --yes` |
| Stream JSON Lines for scripts | `buildshed ~/projects --json`, `buildshed clean ~/projects --yes --json` |
| Review files and ignored directories of 1 GiB or more | `buildshed ~/projects --large 1GiB` |
| Compress files of 1 MiB or more with zstd (level 1–10, default 3) | `buildshed clean ~/projects --compress=7` |
| Unpack what `clean` compressed and list what to rebuild | `buildshed restore ~/projects` |
| Restore only one project of a cleaned directory | `buildshed restore ~/projects/api` |
| Test every archive without unpacking it, such as after a copy | `buildshed restore --check ~/projects` |
| Unpack single archives beside themselves | `buildshed unpack logs/*.zst` |
| Print a shell completion script (bash, zsh, fish, …) | `buildshed completions zsh` |

`--reclaim SIZE` takes the largest eligible outputs first, then the smallest one that
covers the remaining bytes: of 8, 6 and 2 GiB, a 10 GiB goal selects 8 and 2. If the goal
is out of reach, the command fails before cleanup. The goal counts logical bytes; actual
free space can differ, for example with hard links. Worktrees are excluded unless named
in `--only`. This mode skips `REVIEW` rows and conflicts with `--large`, `--compress` and
`--candidate`. `--candidate` and `--compress` cannot be combined either.

`--only` limits what is deleted, not which files are listed or compressed, or which
repositories are packed.

`--json` prints one object per line with `"v":1`. `clean --json` needs `--yes`, and adds
one per change and a last summary, or none after an error, which goes to stderr:

```console
$ buildshed clean app --older-than 0 --yes --json
{"v":1,"type":"candidate","path":{"text":"target"},"bytes":5000003,"hint":"cargo build [--release]"}
{"v":1,"type":"summary","candidates":1,"bytes":5000003,"protected":0}
{"v":1,"type":"deleted","path":{"text":"target"},"bytes":5000003}
{"v":1,"type":"clean_summary","deleted":1,"bytes":5000003}
```

A `protected` record has `bytes` if they were measured. A `review` record with the reason
`unrecognized` is a directory; all others are files.

With `--compress`, a file is reported as `compressed` with the bytes `saved`, or as
`not_compressed` if it stays. A repository to pack is a `pack` record with its `bytes` and
`objects`, then `packed` with the bytes `saved`; the summaries do not count it.

The exit status is 0 on success, also if there is nothing to do or you answer no, 1 on
an error and 2 for wrong arguments.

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
          '/home/me/projects/ml/.venv/bin/python' -m pip install --no-deps -r '/home/me/projects/.buildshed/saved/5c0b7d1f0e6a9d42-ml-.venv.txt'
REBUILD   "web/node_modules"  "npm ci"
1 cache comes back when next used
```

Caches that their tool makes again by itself, such as `__pycache__/`, are only counted.

### Files

- **Size.** For directories with many logs or text data, `--large 64KiB` is worth it: hourly
  logs went from 206 to 24 MB, against 202 MB with the default. It also compresses large
  source files outside Git, where nothing says which files are source, so look at the
  preview first.
- **What is replaced.** Only a file whose archive is at least 5% smaller, decodes byte for
  byte and keeps its permissions, modification time and extended attributes. `restore`
  puts them back.
- **What stays.** Programs, sparse files, files with hard links, ACLs or file flags, and
  on Windows read-only files and those with alternate streams. So does a file that a
  symbolic link in the scan points to; links from elsewhere dangle until `restore`.
- **In Git.** The file must be ignored. If no rule covers its `.zst`, `clean` first adds that
  one path to the repository's local `.git/info/exclude`, where it stays after `restore`.
  The file stays if a rule such as `!*.zst` exempts the archive, or if that exclude file
  is a link.
- **Access.** Neither the archive nor the unpacked file may be open to more people: where a
  new file inherits other access rights (ACLs) from its directory, the original stays.
- **Interrupted runs.** A killed run can leave `.buildshed-compress-*` files, which previews
  list as `REVIEW`; delete them once no buildshed is running.

### Git objects

`--compress` also packs loose Git objects: the last 300 commits of Express went from 42.8 to
1.8 MiB of disk space. Every object stays, also those that nothing refers to, such as a
dropped stash, and existing packs are not touched. Git reads the pack as before, so there
is nothing to restore.

It also removes what a Git that was killed during a fetch or `gc` left in the object
directory: `tmp_*` files that Git itself calls garbage and never reads, once they are
a day old. `git gc` does that after two weeks.

A repository is packed only if it has 1 MiB or more of either, whatever `--large` says,
no lock, no trace of use within `--older-than`, and enough free space. Submodules, bare
repositories, those that Git refuses because they belong to another user, and those whose
object directory is or holds a link stay as they are. One that Git cannot pack gives a
warning, not an error.

### Restoring

`clean DIR` first records what it is about to change in `DIR/.buildshed/log.jsonl`,
which Git ignores, and changes nothing if it cannot. `restore DIR` reads that log,
also after the tree has moved. A `.buildshedkeep` does not stop it. The `README.txt` beside
the log explains it to whoever finds the tree in some years.

- **One project.** Without a log of its own, `restore DIR/app` uses the nearest one above, and
  restores only what lies in `app`, plus the worktrees of its repositories. It says which
  log that is, and refuses one that belongs to another user (not checked on Windows).
- **Other logs.** If you cleaned both `DIR/app` and `DIR`, each has a log. `restore` uses one
  and names the others that have something left as `OTHER LOG`. It looks up to three levels
  below `DIR`; deeper logs you have to know of.
- **Installed versions.** `clean` first saves what every virtualenv and Conda environment held,
  and every `node_modules/` that npm installed without a lockfile, to `DIR/.buildshed/saved/`.
  `restore` prints the commands that install exactly that. Local and editable Python
  packages are only comments in the list. More on
  [virtualenvs](docs/python-caches.md#the-versions-it-held),
  [Conda](docs/python-caches.md#conda-environments) and
  [npm](docs/web-caches.md#an-npm-install-without-a-lockfile).
- **Archives.** An archive is removed once its file is unpacked and on disk, unless it has
  gained links, permissions or attributes that the file would not keep. A file that exists
  is never replaced: if its archive exists too, both stay and are listed as `KEPT`. After a
  problem, the rest go on, and `restore` ends with the errors and a non-zero status.
- **Losses.** An archive or a saved list of versions that is gone is listed as `MISSING`, and
  a list that is not as `clean` saved it as `DAMAGED`, also if you answer no. `--check` also
  fails if a line of the log cannot be read. An archive stays as `BLOCKED` while something
  else, such as a directory, has the name of its file.
- **Commands.** `restore` prints commands and never runs them. They come from the log, and
  `git worktree add` runs the hooks of its repository, so read them first if the tree came
  from someone else. A path or branch that cannot be quoted safely gets no command.
- **Worktrees.** If the branch of a removed worktree has moved since, the line below the
  command names the commit it was at. Outputs of the worktree are listed once it exists
  again, so run `restore` again after adding it. Those cleaned by scanning the worktree
  itself are not: that log went with it.
- **Moved worktrees.** A linked worktree that stayed loses its repository when the tree
  moves. `restore` then prints the `git worktree repair` that connects them again, but none
  in a copy while any part of the original is still linked, because the command could take
  worktrees away from that. `clean` records no worktrees if it changes nothing, or leaves
  them out because of `--only` or `--reclaim`: then run
  `git -C REPOSITORY worktree repair WORKTREE...` yourself.

`unpack FILE.zst...` unpacks single archives without the log, such as those of one project
copied out of the tree. It never overwrites a file and leaves the archives in place.

## Development

| Task | Command |
|---|---|
| All tests | `cargo test --locked` |
| Format and lint | `cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings` |
| Linux tests from macOS or Windows | `docker run --rm -v "$PWD":/src -w /src -e CARGO_TARGET_DIR=/tmp/target rust:1 cargo test --locked` |
| Benchmark two release builds | `python3 tools/bench.py --baseline OLD --candidate NEW` |
| Build a corpus of 71 open-source projects (macOS, about 20 GB) | `S=DIR tools/make_corpus.sh` |

## License

[MIT](LICENSE)
