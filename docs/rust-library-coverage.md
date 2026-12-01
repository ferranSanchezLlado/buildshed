# Rust library coverage

## Snapshot

Source: [crates.io API](https://crates.io/api/v1/crates?page=1&per_page=100&sort=downloads),
queried 2026-12-01 with `page=1`, `per_page=100`, `sort=downloads`. This is the
API's all-time download ranking (not the recent-downloads ranking). The 100
distinct names are grouped by broad purpose below, so group order is not rank
order. Rankings and download counters change over time.

## Ranked crates and artifact dispositions

These are library crates, not artifact names. A crate's presence in a manifest,
lockfile, source tree, or cache is not itself grounds for deletion. All 100
therefore share the same conservative disposition: treat Cargo's `target/` as
an automatically removable build-output candidate only when the project has
`Cargo.toml` and the target has Cargo-specific `.rustc_info.json` or
profile-level `.fingerprint/`, `deps/`, and regular `.cargo-lock` evidence.
The scanner's existing nested-project protection
still applies. Do not remove arbitrary data or snapshots based on a crate name.

### Core/runtime, serialization, parsing and macros

`hashbrown`, `syn`, `getrandom`, `bitflags`, `rand_core`, `rand`, `base64`,
`libc`, `quote`, `proc-macro2`, `windows-sys`, `indexmap`, `thiserror-impl`,
`thiserror`, `itertools`, `cfg-if`, `memchr`, `unicode-ident`, `serde`,
`regex-syntax`, `rand_chacha`, `itoa`, `serde_derive`, `serde_json`, `heck`,
`autocfg`, `log`, `once_cell`, `cc`, `regex-automata`, `socket2`, `smallvec`,
`rustix`, `digest`, `regex`, `aho-corasick`, `block-buffer`, `cpufeatures`,
`linux-raw-sys`, `ryu`, `clap`.

### Platform, synchronization, networking and async

`parking_lot_core`, `windows_x86_64_msvc`, `bytes`, `parking_lot`, `mio`,
`pin-project-lite`, `strsim`, `http`, `sha2`, `num-traits`, `version_check`,
`windows_x86_64_gnu`, `either`, `windows-targets`, `windows_aarch64_msvc`,
`windows_i686_msvc`, `windows_i686_gnu`, `crypto-common`, `semver`, `winnow`,
`tokio`, `lock_api`, `windows_aarch64_gnullvm`, `windows_x86_64_gnullvm`,
`anyhow`, `lazy_static`, `zerocopy`, `futures-core`, `idna`, `toml`,
`futures-util`, `slab`, `scopeguard`, `futures-task`, `typenum`, `hyper`,
`fastrand`, `miniz_oxide`, `rustls`, `shlex`, `crossbeam-utils`,
`percent-encoding`, `generic-array`, `http-body`, `equivalent`, `futures-channel`,
`futures-sink`, `time`, `url`, `errno`, `ppv-lite86`, `tracing-core`, `toml_datetime`,
`tracing`, `clap_lex`, `rustc-hash`, `toml_edit`, `futures-io`, `tempfile`.

## Review-only outputs

`*.profraw` files are LLVM source-based coverage profile data and can contain
valuable test/run data. They are review-only, never an automatic deletion
signal. The rule exposes `cargo::review_file(&OsStr)`, which identifies this
extension; callers must scope it to a directory with `Cargo.toml`. This is an
advisory file filter, not Cargo build-directory evidence.

## Cargo layout reference

The [Cargo Book's build cache guide](https://doc.rust-lang.org/cargo/guide/build-cache.html)
documents the target directory and the separate profile subdirectories (such
as `debug` and `release`), including `deps` and `.fingerprint`. Cargo's
implementation creates the lock file at the profile root
([Cargo `build_dir` layout](https://github.com/rust-lang/cargo/blob/master/src/cargo/core/compiler/build_dir.rs)).
The fallback therefore requires all three markers in the same `target/debug`
or `target/release` profile, rather than assuming they are directly under
`target/`.

## Rule behavior

The Cargo recognizer requires an exact `target` directory name, a sibling
`Cargo.toml`, and either `.rustc_info.json` (Cargo's rustc metadata marker) or
the complete three-marker profile layout described above.
Evidence traversal rejects symlink components. `Cargo.lock`, `*.profdata`,
snapshots, coverage files other than review-filtered `.profraw`, and files
merely named after a crate do not establish an automatically removable target.
