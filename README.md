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
CANDIDATE     2.9 MiB  "ml/__pycache__"  [rebuild this directory from its Python source files]
WORKTREE        366 B  ".worktrees/old-experiment"  [old-experiment]
4 candidates, 303.3 MiB
1 protected (use -v to list)
$ buildshed clean projects
...same preview...
Delete 4 outputs (303.3 MiB)? [y/N] y
DELETED         366 B  ".worktrees/old-experiment"
DELETED     209.8 MiB  "api/target"
DELETED       2.9 MiB  "ml/__pycache__"
DELETED      90.6 MiB  "web/node_modules"
Deleted 4 outputs (303.3 MiB).
```

The protected entry was `sdk/`, which holds a `.buildshedkeep` file. The hint in
brackets says how to rebuild each output. Sizes are logical bytes, largest first.

When more than three outputs under 1 MiB share a hint, they share one row; `-v`
lists each one. The totals always count every output:

```console
CANDIDATE    17.3 MiB  347 small outputs like "flask/tests/__pycache__"  [rebuild this directory from its Python source files]
459 candidates, 7.1 GiB
413 small outputs grouped (use -v to list)
```

Outputs written in the last 7 days are kept, so a fresh build is not
deleted out from under you. The summary counts them, for example
`2 modified within 7d (use --older-than 0 to include)`.

## What it finds

| Area | Examples |
|---|---|
| Rust, PHP, Go | Cargo `target/` and split build caches, Composer `vendor/`, Go `vendor/` |
| JavaScript | `node_modules/` (npm, pnpm, Yarn, Bun, Deno), Next.js `.next/`, Turborepo, Angular and bundler caches, project-local npm caches, `.tsbuildinfo` |
| Python | Virtualenvs, `__pycache__/`, pytest, mypy and Ruff caches, tox environments, pip wheel caches |
| JVM and .NET | Maven, Gradle and sbt outputs, individual `.class` files, restored `obj/` |
| C and C++ | CMake and Meson build directories, Ninja and SCons logs, relocatable objects beside their source |
| Others | Bazel, Zig, Mix, rebar3, Dune, Cabal, Lean, SwiftPM, Dart, Julia, Terraform, pre-commit, Xcode, MSBuild, AWS CDK, CocoaPods, Pixi, PlatformIO, vcpkg |
| Git | Clean, branch-backed linked worktrees, including ones outside the scan root when it contains their owning repository |

Each rule needs a manifest plus tool-specific markers, not just a directory
name. See [build outputs and evidence by tool](docs/build-caches.md) for the
full list and the `--only` names.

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

- **Evidence, not names.** A rule matches only with its manifest and markers.
  Configured output paths say where to look, not what to delete. Buildshed never
  runs build scripts.
- **Git decides ownership.** Inside a repository, an output must be ignored
  and untracked: the directory itself, or every entry in it, as with `*.pyc`.
  Paths in non-Git repositories stay.
- **`.buildshedkeep` wins.** An empty `.buildshedkeep`, in any letter case, protects
  its directory and everything below. A marker inside a candidate protects the
  whole candidate.
- **Age gate.** Anything modified within `--older-than` (default `7d`) stays.
- **Sealed and foreign trees.** Buildshed never enters a macOS or iOS bundle
  (`.app`, `.framework`, `.appex` and other bundle extensions, with an
  `Info.plist`), so nothing in it is cleaned, reviewed or compressed. An output
  that contains a built bundle, such as `target/`, is still removed whole.
- **Installed packages.** A virtualenv or `node_modules` that is not itself a
  candidate is not searched for outputs, apart from the caches of tools such as
  webpack and Vite in `node_modules`. Nor is one you scan directly, or a
  directory inside it.
- **Unreadable is not empty.** A directory buildshed cannot read stays, and so does
  any output with an unreadable entry; the scan goes on.
- **Stale worktrees.** Dirty, locked, detached and current worktrees stay, and an
  ignored file counts as dirty. Removing a worktree keeps its branch. Worktrees outside `DIR` are offered only when
  `DIR` contains the repository that owns them, so scanning one linked worktree
  never removes its siblings.
- **Outputs inside worktrees.** A linked worktree in `DIR` is scanned like any
  other project, even if it is dirty or detached, when `DIR` also contains the
  repository that owns it. Its own index and ignore rules decide, and its large
  files are reviewed too. Outputs in worktrees outside `DIR` are not offered.
- **Separate checkouts.** Buildshed does not enter submodules, locked worktrees,
  or any other checkout whose `.git` is a file. Clean their outputs by scanning
  them directly, for example `buildshed clean repo/sub`.
- **Revalidation.** `clean` checks each path again right before deleting it and
  stops at the first failure. Up to 16 small outputs share one reading of the Git
  index. This is not atomic: stop active builds first.

## Reading the preview

| Label | Meaning |
|---|---|
| `CANDIDATE` | Recognized output that `clean` deletes. The hint shows how to rebuild it. |
| `WORKTREE` | Stale linked worktree. Removal keeps its branch. |
| `PROTECTED` | Kept, with the first reason, such as `[keep marker]`, `[application bundle]`, `[unreadable]` or `[separate Git checkout; scan it directly]`. Listed with `-v`; otherwise only counted. |
| `REVIEW` | Informational only: a file at or above `--large` (default 50 MiB), or one that looks generated, such as `.DS_Store`. With `--compress`, the reason says why a large file stays, such as `[its .zst would not be ignored by Git]`. |
| `COMPRESS` | With `--compress`: `clean` archives this file. |

During `clean`, `DELETED` and `COMPRESSED` lines report each change.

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
| Compress large files with zstd (level 1–10, default 3) | `buildshed clean ~/projects --compress=7` |
| Unpack what `clean` compressed and list what to rebuild | `buildshed restore ~/projects` |
| Unpack one archive beside itself | `buildshed unpack logs/server.log.zst` |
| Print a shell completion script (bash, zsh, fish, …) | `buildshed completions zsh` |

`--reclaim SIZE` works for both preview and `clean`. It takes the largest
eligible outputs first, then the smallest one that covers the remaining
bytes. Ties go by path. For example, with 8, 6 and 2 GiB outputs, a 10 GiB
goal selects 8 and 2. If the goal is out of reach, the command fails before
cleanup. The goal counts logical bytes; actual free space can differ, for
example with hard links. Worktrees are excluded unless named in `--only`.
This mode skips file review and conflicts with `--large`, `--compress` and
`--candidate`.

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

With `--compress`, a file is reported as `compressed` with the bytes `saved`, or as
`not_compressed` if it stays: its archive would not be smaller or would lose metadata.

Compression is opt-in and cannot be combined with `--candidate`. Buildshed keeps
the original unless the archive is smaller and decodes byte-for-byte. `unpack`
never overwrites an existing file and leaves the `.zst` in place. Neither writes
a file that would inherit an access control list (ACL) from its directory:

```console
$ buildshed clean projects --compress=7 --yes
COMPRESS    114.4 MiB  "logs/server.log"  [level 7]
0 candidates, 0 B
1 compression candidate
1 protected (use -v to list)
COMPRESSED  114.4 MiB  "logs/server.log"  [saved]
Compressed 1 file (114.4 MiB saved).
$ buildshed unpack projects/logs/server.log.zst
UNPACKED  "projects/logs/server.log"
$ buildshed unpack projects/logs/server.log.zst
error: "projects/logs/server.log.zst": output already exists: "projects/logs/server.log"
```

A killed run can leave a `.buildshed-compress-*` file behind. Previews list it as
`REVIEW` whatever its size; delete it once no buildshed is running.

## Restoring

`clean DIR` first records what it is about to change in `DIR/.buildshed/log.jsonl`,
which Git ignores, and changes nothing if it cannot. `restore DIR` reads that log,
also after the tree has moved:

```console
$ buildshed restore projects
UNPACK    "logs/server.log"
Unpack 1 file and remove the archives? [y/N] y
UNPACKED  "logs/server.log"
WORKTREE  git -C '/home/me/projects/lib' worktree add -- '/home/me/projects/wt/topic' 'topic'
REBUILD   "cargo build [--release]"
          "api/target"
REBUILD   "npm ci"
          "web/node_modules"
```

- An archive is removed once its file is unpacked and on disk. One that has gained
  links, permissions or attributes the file would not keep stays. A file that exists is
  never replaced: if its archive exists too, both stay and are listed as `KEPT`.
- After a problem, such as a damaged archive or an unreadable directory, the rest go
  on, and `restore` ends with the errors and a non-zero status.
- `restore` prints commands and never runs them. They come from the log, so read
  them first if the tree came from someone else. A worktree whose path or branch a
  terminal would not show as it is gets no command.
- Outputs of a removed worktree are listed once it exists again, so run `restore`
  again after adding it. Those cleaned from another `DIR`, such as the worktree
  itself, are not listed: its log went with it.
- The log belongs to the directory you clean: run `clean` on the directory you
  will archive, and restore that same directory.
- `.buildshedkeep` stops `clean`, not `restore`.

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
| npm cache rule and audit | [docs/package-stores.md](docs/package-stores.md) |
| Virtualenv and pip wheel cache rules | [docs/python-caches.md](docs/python-caches.md) |
| Node and TypeScript caches | [docs/web-caches.md](docs/web-caches.md) |
| Compression measurements | [docs/compression.md](docs/compression.md) |
| Peer tools and filesystem research | [docs/cleanup-tool-research.md](docs/cleanup-tool-research.md) |
| Optimization trials | [docs/optimization-trials.md](docs/optimization-trials.md) |

## License

[MIT](LICENSE)
