# Historical large-file compression: evidence

> **Scope:** Historical external-CLI evaluation: buildshed `78c2e2a`, macOS arm64/APFS, Zstandard 1.5.7. For the embedded implementation and platform checks, see the [portable compression report](../reports/Portable%20compression%20for%20Buildshed.md).

## Options

| Option | Notes |
|---|---|
| Native filesystem | Keeps paths working, but policies differ: [NTFS](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/compact), [Btrfs](https://btrfs.readthedocs.io/en/latest/Compression.html), [OpenZFS](https://openzfs.github.io/openzfs-docs/Basic%20Concepts/Data%20Storage/Compression.html). Don't silently change them. |
| gzip | Broad tools, lossless stream; [levels stop at 9](https://www.gnu.org/software/gzip/manual/gzip.html), so it doesn't map ten settings transparently. |
| Zstandard stream | Standard [format](https://www.rfc-editor.org/rfc/rfc8878); [levels 1–10](https://github.com/facebook/zstd/blob/dev/programs/zstd.1.md). Use `.zst`; buildshed accepts `--compress=1` … `--compress=10` (default 3). Historical CLI required installed `zstd`. |
| Sidecar | Retains source but does not save space. Keep both after failed verification; sidecar alone is not deletion evidence. |

## Safety and limits

The frame stores data only; the archive file itself carries the mode, modification time and extended attributes, which are read back and compared before the source goes, and `restore` returns them. Never enter application bundles (`.app`, `.framework`, … with an `Info.plist`): their code signatures seal every file. Exclude multiply-linked and special-permission files, and executables that begin like a program (ELF, Mach-O, PE, `#!`); on Windows also read-only files and alternate streams. Darwin checks ACLs/flags; `com.apple.provenance` names the creating program, cannot be copied and is ignored. Linux ACLs (`system.*`) are refused, and so is a file whose attributes the archive does not accept, such as a different SELinux label. A new file that inherits an ACL from its directory is not published, neither as an archive nor when unpacking. Network metadata unsupported; Windows needs validated policy.

Recheck route, source stamp, Git/markers before work, no-clobber publication, and source removal; descriptor must match scanned file. Sync archive and parent before unlink, sync parent again. Not atomic two-name replacement or protection from hostile writers. Temporary space required; errors leave source intact.

## Demo and release evaluation

The initial round trip on **5,422,349 bytes** of seeded sensor logs gave **684,897 / 756,511 / 675,952 / 619,681 bytes** at levels 1/3/7/10. Equally long pseudorandom input grew to 5,422,485 bytes at every level. Level alone cannot predict savings: measure the real archive before publishing.

The end-to-end fixture combined independently seeded logs, a randomized dump of buildshed source files, zlib-compressed data, and pseudorandom bytes. Three runs per level on fresh copies, randomized order; independently decoded every replacement and compared all original bytes. **Two of four files** were replaced at each level.

| Level | Total logical bytes after (before: 19,410,843) | Median cleanup time |
|---:|---:|---:|
| 1 | 6,928,919 | 100 ms |
| 3 | 6,733,188 | 100 ms |
| 7 | 6,631,792 | 147 ms |
| 10 | 6,574,296 | 211 ms |

In six paired codec/verification trials on that corpus, `--single-thread` took a median **0.934×** the default encoder time and retained 5,613 additional bytes. That trial used small files, where threads hardly help. On a 194 MiB log, up to four threads cut the whole run from 0.81 to 0.46 s at level 3 and from 2.41 to 0.67 s at level 9, with sizes within 0.2% and peak memory of 75 and 180 MB instead of 7 and 23 MB, so the encoder is now multithreaded. The hybrid benchmark with compression **off** (two seeds, two pairs each, worktrees included) verified identical stdout and surviving trees.

Long-distance matching with a window of 2^27, the most that `zstd -d` accepts without an option, was added on 500 MB files (M-series Mac, four threads, whole run, medians of three to five; one run at level 9). Decoding a large archive then needs about 128 MB of memory. The default sampling rate cost about twice the extra time at level 3 for 3% less output, so one in 2^9 positions is sampled.

| File, level | Archive before → after | Time | Peak memory |
|---|---:|---:|---:|
| tar of Rust crates, 3 | 55.2 → 50.3 MB | 0.81 → 1.15 s | 79 → 155 MB |
| tar of Rust crates, 9 | 45.1 → 42.5 MB | 2.1 → 1.9 s | 177 → 216 MB |
| random server log, 3 | 194.8 → 194.4 MB | 1.53 → 1.65 s | 86 → 155 MB |

Revisit level guidance and native filesystem support with real archived workloads on the target filesystem.
