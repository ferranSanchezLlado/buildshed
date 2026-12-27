# Python virtualenvs

A virtualenv, a directory of any name with `pyvenv.cfg`, matches if the project beside it
says what to reinstall:

| Evidence | Accepted |
|---|---|
| Lock or requirements file | `requirements.txt`, `uv.lock`, `poetry.lock`, `Pipfile.lock`, `pdm.lock`, `pylock.toml` |
| `pyproject.toml` | A nonempty `project.dependencies`, or a package other than `python` in `[tool.poetry.dependencies]` |

A `pyproject.toml` that only configures tools, lists no dependencies or calls
them `dynamic` is not enough. Buildshed does not compare the list with what is
installed. An environment with an unexpected top-level entry, such as
`notes.txt`, is kept as protected. So is one with lines added at the end of
`bin/activate` or `bin/activate.fish`, such as variables with a password. A change
elsewhere in them, or in the scripts of other shells, goes unnoticed.

A session's virtualenv in `.nox/` matches with the `noxfile.py` above it instead. Any
other directory with a `pyvenv.cfg` is listed as protected and never entered:
what looks like a build output inside, such as a `node_modules/` or a
`__pycache__/`, belongs to an installed package.

### Without a list beside it

Then a virtualenv matches only if the list that `clean` saves (below) restores all of it:

- a `.py` or `.ipynb` file or a `pyproject.toml` lies beside it;
- it was made for Python 3.9 or later, whose `pip` records if a package came from elsewhere
  than an index, and cannot see the packages of the system;
- `pip` or uv installed every package from an index. One from a URL, a repository, a
  directory or a file keeps it, as does a local version such as `2.1.0+cu118`, which the
  usual index does not have;
- every file is in the record of a package, was made with the environment, or is the
  bytecode of a recorded file. A script or a Jupyter kernel added by hand keeps it.
  An edit in a recorded file goes unnoticed, as in `node_modules/`.

Neither `pip` nor uv records which index a package came from. One from a private index, or
from a directory given with `--find-links`, looks like any other: add a `.buildshedkeep` if
that may be gone.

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
`restore` names the list but gives no command.

# Conda environments

A Conda environment, a directory of any name with `conda-meta/history`, matches if the list
that `clean` saves restores all of it. An `environment.yml` is not enough: it rarely names
exact versions, and packages may have been added since.

- A `.py` or `.ipynb` file, a `pyproject.toml` or an `environment.yml` lies beside it.
- Every package is from a channel on `conda.anaconda.org`, or from Anaconda's own on
  `repo.anaconda.com`. One from a private channel, a file or a directory keeps it.
- For what `pip` or uv installed in it, the rules are those of a virtualenv without a list.
- Every file is in the record of a package. Your own files keep it, and so do pinned
  versions, variables from `conda env config vars set` and activation scripts, which are
  files there. An edit in a recorded file goes unnoticed.

The list in `.buildshed/saved/` is an `environment.yml` with the exact version and build of
each package, and with those of `pip`. It works only on the same kind of system.
`restore` prints the `conda env create` for it. An environment that shares its files with
Conda's package cache through hard links frees little space until `conda clean` empties
that, too.

# Tool caches

| Candidate | Evidence |
|---|---|
| `.mypy_cache/` | The `CACHEDIR.TAG` says that mypy made it |
| `.ruff_cache/` | `CACHEDIR.TAG`, and a `.gitignore` that says that Ruff made it. Ruff before 0.3 did not write that: then a `pyproject.toml`, `setup.cfg`, `ruff.toml` or `.ruff.toml` beside it |
| `.pytest_cache/` | `CACHEDIR.TAG` and pytest's `README.md` |

`.hypothesis/` stays: it holds the failing examples that Hypothesis found.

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
