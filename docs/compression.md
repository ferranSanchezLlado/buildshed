# Large-file compression: decision and evidence

**Historical evaluation:** this page describes the original external-CLI implementation against purgo `78c2e2a`, macOS arm64, APFS, Zstandard 1.5.7. For the embedded implementation and cross-platform comparison see the [portable compression report](../reports/Portable%20compression%20for%20purgo.md).

## Alternatives

| Option | Useful property | Decision |
|---|---|---|
| Filesystem-native compression | Keeps paths and applications working. | [NTFS `compact`](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/compact) doesn't offer ten comparable strengths. [Btrfs](https://btrfs.readthedocs.io/en/latest/Compression.html) and [OpenZFS](https://openzfs.github.io/openzfs-docs/Basic%20Concepts/Data%20Storage/Compression.html) have different scope and rewrite semantics. Do not silently change a directory, dataset, or volume policy. |
| gzip archive | Standard tools, lossless streams. | gzip's [documented strengths](https://www.gnu.org/software/gzip/manual/gzip.html) stop at 9. Mapping ten settings onto it would obscure what the parameter does. |
| Zstandard stream | A standardized [format](https://www.rfc-editor.org/rfc/rfc8878), independent decoder, and actual [encoder levels 1–10](https://github.com/facebook/zstd/blob/dev/programs/zstd.1.md). | Use a separate `.zst`, never disguise it under the original filename. `0` is purgo's explicit **off**, not zstd's default-level convention. The CLI avoids a bundled native codec; the tradeoff is requiring `zstd` for opt-in cleanup. |
| Sidecar without removing source | Easiest recovery. | Does not reduce occupied space. Keep both if a final check fails after publication. An existing sidecar is never evidence that a source can be removed. |

## Safety and limits

The archive carries the data stream only. Eligibility checks exclude multiple links, executables, special permission bits, non-owner or owner-read-only files, and visible extended attributes. On Darwin, explicitly check extended ACLs and file flags. The one allowed attribute, OS-managed `com.apple.provenance`, must match on the archive; purgo never writes or strips it. On Linux, reject listed xattrs, including POSIX ACL xattrs. There is no claim to support arbitrary network filesystem metadata. Windows streams, reparse points, and security descriptors need a separately validated policy before enabling compression there.

The transaction rechecks the route, source stamp and Git/marker protection before work, before no-clobber publication, and before source removal. The source descriptor must match the scanned file. Sync the verified archive and parent directory before unlinking, then sync the parent again. This is crash-conscious, not an atomic two-name replacement or protection against hostile concurrent writers. Available space must accommodate the temporary archive; write or verification errors leave the source in place.

## Demo and release evaluation

The initial round trip on **5,422,349 bytes** of seeded sensor logs gave **684,897 / 756,511 / 675,952 / 619,681 bytes** at levels 1/3/7/10. Equally long pseudorandom input grew to 5,422,485 bytes at every level. Level alone cannot predict savings: measure the real archive before publishing.

The end-to-end fixture combined independently seeded logs, a randomized dump of purgo source files, zlib-compressed data, and pseudorandom bytes. Three runs per level on fresh copies, randomized order; independently decoded every replacement and compared all original bytes. **Two of four files** were replaced at each level.

| Level | Total logical bytes after (before: 19,410,843) | Median cleanup time |
|---:|---:|---:|
| 1 | 6,928,919 | 100 ms |
| 3 | 6,733,188 | 100 ms |
| 7 | 6,631,792 | 147 ms |
| 10 | 6,574,296 | 211 ms |

In six paired codec/verification trials on that corpus, `--single-thread` took a median **0.934×** the default encoder time and retained 5,613 additional bytes. Keep the bounded, single-thread encoder for this serial cleanup path; this small warm-cache trial does not predict performance on multi-gigabyte files. The hybrid benchmark with compression **off** (two seeds, two pairs each, worktrees included) verified identical stdout and surviving trees. Revisit level guidance and native filesystem support with real archived workloads on the target filesystem.
