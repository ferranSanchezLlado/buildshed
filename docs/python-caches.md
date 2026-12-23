# Python virtualenvs

`.venv/` and `venv/` match when they hold `pyvenv.cfg` and the project beside
them says what to reinstall:

| Evidence | Accepted |
|---|---|
| Lock or requirements file | `requirements.txt`, `uv.lock`, `poetry.lock`, `Pipfile.lock`, `pdm.lock`, `pylock.toml` |
| `pyproject.toml` | A nonempty `project.dependencies`, or a package other than `python` in `[tool.poetry.dependencies]` |

A `pyproject.toml` that only configures tools, lists no dependencies or calls
them `dynamic` is not enough. Buildshed does not compare the list with what is
installed. An environment with an unexpected top-level entry, such as
`notes.txt`, is kept as protected.

A session's virtualenv in `.nox/` matches with the `noxfile.py` above it instead. Any
other directory with a `pyvenv.cfg` is listed as protected and never entered:
what looks like a build output inside, such as a `node_modules/` or a
`__pycache__/`, belongs to an installed package.

### The versions it held

Before `clean` deletes a virtualenv, it writes what was installed to
`.buildshed/saved/`, as a requirements file. Without that list, unpinned
requirements would bring today's versions, and packages added by hand would be lost.

| Installed | In the list |
|---|---|
| From an index | `name==version`, also for old `.egg-info` packages |
| From a URL or a repository | `name @ URL`, with the exact commit (PEP 610's `direct_url.json`) |
| From a local directory or file, or editable | A comment that names it: install it by hand |
| Name, version or URL with unexpected characters | A comment, so that nothing in it reaches `pip` |

The first line names the Python version and the system. The list knows neither the
index that a package came from, nor its hash. Packages of the system that
the environment could see (`include-system-site-packages`) are not listed; a comment says so.
tox and nox accept only environments that they made themselves, so for theirs
`restore` names the list but gives no command. Conda environments stay, as before.

# Python bytecode

A `__pycache__/` matches when it holds only CPython `.pyc` files, pytest's
included, with their `.py` files in the directory above. Python never imports a
`.pyc` from there without its source, but that file may be the last copy of
someone's code: one of them keeps the directory, with the reason
`holds bytecode without its source file`.

# Python pip wheel cache rule

| Requirement | Evidence/check |
|---|---|
| Explicit, project-local cache only | Exact `.cache/pip/wheels/aa/bb/cc/<50-hex>` layout beneath a project root with metadata directly at that root; project root must be within the active scan scope. No `PIP_CACHE_DIR`, home/global cache, or ancestor-marker inference. |
| Actual pip structure | SHA-224 key split `2/2/2/50`, from pip 26.1.1 [`pip/_internal/cache.py`](https://github.com/pypa/pip/blob/26.1.1/src/pip/_internal/cache.py). Each directory component must be a non-symlink directory. |
| Repeatable/rebuildable origin | Bounded (16 KiB), no-follow `origin.json`; HTTPS URL on `files.pythonhosted.org`; `archive_info.hashes.sha256` must be exactly 64 hex digits. Local, VCS, alternate/private hosts, and malformed metadata are retained. |
| Actual wheel data | PEP 427-shaped `.whl` filename; regular file with ZIP local-header, central-directory, and EOCD indicators. Any unrelated file or symlink rejects the whole candidate. Runtime is offline. |
| Real pip fixture | `tests/fixtures/pip-wheel.whl` and `pip-origin.json` were copied from a disposable `pip 26.1.1 wheel --no-deps --no-binary=:all: sampleproject==4.0.0` run. Unit near-miss table covers private host, local URL, and invalid hash; CLI test scans then cleans the fixture. |
| Broad package metadata corpus | `python3 scripts/pypi-wheel-corpus.py 3000` fetched [3,000 project names](pypi-corpus.txt) from the top-PyPI 30-day ranking and PyPI JSON metadata: 2,959 projects had wheels; 926,139 real wheel filenames, of which 926,061 matched the script's basic filename shape. Snapshot source: [top-pypi-packages](https://hugovk.github.io/top-pypi-packages/top-pypi-packages-30-days.min.json); wheel metadata source: `https://pypi.org/pypi/{project}/json`. |

The corpus measures actual PyPI names and wheel filenames, **not** per-wheel
recognition or cleanup compatibility. End-to-end cleanup was demonstrated only
with the one pip-produced `sampleproject` cache entry. The network-fetching
corpus script is a manual research tool and is not run by application code or
ordinary tests.
