# CACHEDIR.TAG and Buildshed

## What the tag means, and who emits it

### Takeaway
`CACHEDIR.TAG` is a directory-level cache hint, not a deletion instruction. A generic Buildshed deletion rule would turn an opt-in backup/archive convention into a destructive cleanup policy; the strongest concrete fit is review-only recognition of a valid tag, or keeping the current conservative treatment of the filename.

### Cited Findings
- The 43-byte ASCII signature is exactly `Signature: 8a477f597d28d172789f06886806bc55`; it must begin at byte zero, is case-sensitive, and the tag must be an ordinary file (not a symlink). Bytes after the signature are unrestricted except for the UTF-8/comment convention. [Cache Directory Tagging Specification](https://bford.info/cachedir/)
- Tag semantics cover the containing directory and all descendants, which the application considers regenerable cached data; applications should put the tag at the topmost cache directory. [Specification: Application Semantics](https://bford.info/cachedir/)
- The specification says backup/transfer tools may honor the tag if configured, but explicitly warns that it is only a hint, recommends informing users of excluded directories, and says system software should not unilaterally delete arbitrary cache files because applications differ in cache aging/management. [Specification: Application Semantics and Security Considerations](https://bford.info/cachedir/)
- Borg's `borg create --exclude-caches` excludes directories containing a CACHEDIR.TAG; it is an explicit backup option. [Borg create docs](https://borgbackup.readthedocs.io/en/stable/usage/create.html)
- Restic's `backup --exclude-caches` excludes tagged directory contents but keeps the tag file; this is also an explicit backup option. [Restic backup docs](https://restic.readthedocs.io/en/stable/040_backup.html#excluding-files)
- Real emitters include pytest: its cache provider writes the standard signature and a comment naming pytest. [pytest cacheprovider source](https://github.com/pytest-dev/pytest/blob/main/src/_pytest/cacheprovider.py); Cargo's cache library likewise documents/writes the tag for target cache directories. [Rust `cachedir` project / Cargo example](https://github.com/jstasiak/cachedir)

### Inferences
- Presence of the marker—even a correctly signed one—does not establish that Buildshed can safely remove the directory now, that contents are all disposable to the user, or that deleting them is equivalent to an application-supported cache-clear operation. Deletion also risks racing a live tool or removing user data mistakenly placed beneath a tagged cache.

### Gaps
- The specification's application-support list is historical and not an exhaustive registry. No claim is made that the cited emitting tools are the only current emitters.

## Contrast with current Buildshed behavior and a safe rule

### Takeaway
Current Buildshed behavior is deliberately narrower than generic tag-based deletion: CACHEDIR.TAG is an unconditional filename-only *review candidate*, while actual removal requires a tool-specific signature. Preserve that boundary; if improving tag handling, make it valid-signature, review-only recognition with no recursive scan, deletion, or added traversal.

### Cited Findings
- `src/rules/review.rs` treats the exact basename `CACHEDIR.TAG` as a review candidate without reading its contents; its module comment states these predicates never authorize removal. Review selection adds tool-specific filename filters only with project context.
- `src/rules/python.rs` has more specific tool recognizers: `.pytest_cache` requires `CACHEDIR.TAG` and `README.md`; `.mypy_cache` and `.ruff_cache` require the valid signature and nearby project config. They yield `Match::cache`/`Match::build`, subject to removal checks. `has_valid_tag` uses `symlink_metadata`, requires a regular file, and compares the exact signature prefix.
- The generic signature has no owner/tool identifier required by the specification; it is used by multiple unrelated applications (including pytest and Cargo), so it cannot identify a Buildshed-specific cleanup recipe. [Specification](https://bford.info/cachedir/); [pytest source](https://github.com/pytest-dev/pytest/blob/main/src/_pytest/cacheprovider.py)

### Inferences
- Generic auto-deletion would be broader than existing Buildshed rules and would bypass the project/tool evidence that makes recognized outputs reproducible. It could also scan beyond the configured scope or follow unsafe paths if implemented naively.
- Best concrete rule: keep current review behavior, optionally tighten it to recognize a *valid regular-file signature* while remaining review-only. Do not treat malformed tags, symlink tags, or mere matching names as deletion authorization. This creates a useful, accurate signal without recursive inspection or removal.
- Reproducible fixture for tests: create a temp project with `pyproject.toml`; inside it create `cache/CACHEDIR.TAG` with the exact 43-byte signature followed immediately by arbitrary bytes and a nested `cache/sub/keep.txt`. Verify review can surface the tag while clean mode leaves both directory and nested file untouched. Repeat with empty, wrong-case, prefixed, truncated, and symlink `CACHEDIR.TAG`; none should count as a valid tag. Include a separate `.pytest_cache` fixture with the existing README/tag evidence to ensure the tool-specific recognizer remains intact.

### Gaps
- Whether Buildshed's UI/report currently communicates the difference between review candidates and deletion-authorized matches should be verified before changing user-facing wording.
