# npm package cache

Purgo cleans an npm download cache only when `.npmrc` or `npm_config_cache` points to a project-local directory. It leaves the global cache and the project’s cache index alone.

The unit of cleanup is one `content-v2/sha512/aa/bb/` directory. Every blob in it must be a regular file, match its SHA-512 filename, and have a matching `package-lock.json` integrity entry for a public npm registry tarball. Verification streams at most 512 MiB per blob. A single unrecognized neighbor keeps the whole directory.

## Real npm cleanup

A disposable `react-scripts@5.0.1` install produced the [per-package results](npm-cache-corpus.tsv) below on arm64 macOS with Node v24.22.2 and npm 11.19.1. Both release builds ran `purgo clean` on copies of the same cache.

| What the audit counted | Before each run | Removed by `771643d` | Removed by `df611ed` |
|---|---:|---:|---:|
| Distinct npm package names | 1,094 | 0 | 1,076 had at least one tarball removed |
| Distinct cached tarballs referenced by the lockfile | 1,212 | 0 | 1,190 |
| npm cache index files | 2,348 | 0 | 0 |

For 1,072 names, all cached tarballs were removed; four saw partial removals and 18 saw none. Counts use the public registry URL so a tarball shared by two package names counts once as a blob and once for each name. With zero removals in the baseline, a cleanup multiplier is undefined.

## What “10×–100×” measures

The last revision before the npm cache rule, `771643d`, had 380 entries in its checked-in coverage inventories: 60 web (10 each for JavaScript, TypeScript, CSS, PHP, Ruby and Dart), 70 native (seven ten-entry cohorts), 100 Python projects, 100 Rust crates and 50 system/scripting entries (five ten-entry cohorts). These were ranked package or repository names with artifact-policy notes.

The 1,076 npm names with observed removals are **35.9×** the size of the closest old list (30 JavaScript, TypeScript and CSS repositories), **17.9×** the size of the full web inventory (60 entries), and **2.8×** the size of all old inventories combined (380 entries). These are list-size comparisons between different cohorts. The [3,000 PyPI names](pypi-corpus.txt) added since that revision come from a metadata audit and are outside the measured cleanup counts.

The old binary already recognized evidenced `node_modules` installations for npm, pnpm and Yarn Classic, plus Parcel and Next.js build caches. These rules select directories by layout and project evidence. The new npm rule likewise does not use a package allowlist: each name in the audit is evidence of an observed cleanup outcome for a particular input cache, and eligibility for other caches depends on the shard and lockfile evidence above.

## Reproduce the comparison

From the repository root, with Node and npm installed:

```sh
baseline=$(mktemp -d)
git archive 771643d | tar -xf - -C "$baseline"
cargo build --release --locked --manifest-path "$baseline/Cargo.toml" --target-dir "$baseline/target"
cargo build --release --locked
python3 scripts/npm-cache-corpus.py target/release/purgo \
  --baseline "$baseline/target/release/purgo" --snapshot /tmp/npm-cache-corpus.tsv
```

> **Current CLI:** the script calls `purgo clean <project>` with no flags.
> Today that call refuses to run without a terminal and skips outputs modified
> in the last 7 days, so it needs `--yes --older-than 0` before it can
> reproduce these counts. The two measured revisions predate both changes.

The audit installs `react-scripts@5.0.1` with lifecycle scripts disabled and a fixed npm resolution cutoff (2026-12-01 UTC). It moves `node_modules` outside the scan root and copies the resulting cache and project files before either cleanup. Both runs count actual on-disk removals from the same input. It checks that `.npmrc`, `package.json`, `package-lock.json` and every cache index file survive byte-for-byte. The cutoff limits version drift; registry metadata, npm versions and platform-specific optional dependencies can still change a rerun's totals.
