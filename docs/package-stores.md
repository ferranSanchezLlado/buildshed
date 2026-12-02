# npm package cache

Purgo cleans an npm download cache only when `.npmrc` or `npm_config_cache` points to a project-local directory. It leaves the global cache and the project’s cache index alone.

The unit of cleanup is one `content-v2/sha512/aa/bb/` directory. Every blob in it must be a regular file, match its SHA-512 filename, and have a matching `package-lock.json` integrity entry for a public npm registry tarball. Verification streams at most 512 MiB per blob. A single unrecognized neighbor keeps the whole directory.

### Real cleanup run

A disposable `react-scripts@5.0.1` install with npm 11.19.1 produced these results on macOS, with package lifecycle scripts disabled:

| What the audit counted | Before | Removed by `purgo clean` |
|---|---:|---:|
| Distinct packages with cached tarballs | 1,094 | 1,075 had at least one tarball removed |
| Distinct cached tarballs referenced by the lockfile | 1,212 | 1,190 |
| npm cache index files | 2,348 | 0; all were byte-for-byte unchanged |

The audit moved `node_modules` outside the scan root so these numbers measure only cached downloads. It also checked that `package.json` and `package-lock.json` survived unchanged. To repeat with current registry data, build with `cargo build --release --locked` and run `python3 scripts/npm-cache-corpus.py target/release/purgo`. Transitive versions and totals can change.
