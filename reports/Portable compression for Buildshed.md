# Portable compression for Buildshed

## Recommendation

Use standard Zstandard frames with Rust's `zstd` crate and bundled `libzstd`: no runtime `zstd` executable or system library, while retaining independent decoder support. This bundles C code; target compiler/linker remain build requirements. Avoid a container for one opaque stream. Pure-Rust `ruzstd` has conflicting level documentation; gzip/DEFLATE is a compatibility-first alternative. This is a design recommendation; implementation state is separate.

| Decision | Evidence / boundary |
|---|---|
| Wire format | [RFC 8878](https://www.rfc-editor.org/rfc/rfc8878.html) frames; dictionaries/windows affect interoperability. Avoid custom dictionaries and unusually large windows without distribution policy. Checksums are not authentication. |
| Build/runtime | [`zstd`](https://docs.rs/crate/zstd/latest) defaults bundle C; `pkg-config` links system lib. CMake is documented for cross-builds but adds build dependency; `bindgen` needs libclang. |
| Alternatives | ZIP/7z carry entries/metadata; tar does not compress. gzip/DEFLATE, xz, Brotli, LZ4, bzip2 each trade ratio, speed, memory, or wrapper features. [Format comparison notes](../research_notes/Portable%20compression%20for%20Buildshed/codecs.md). |
| Platform evidence | Native macOS arm64 test; Linux x86-64/Windows x86-64 release builds linked and test executables cross-compiled. Windows PE had no `zstd.dll`. Native Linux/Windows CI configured; cross-build is not filesystem validation. See [Windows safeguards](../research_notes/Portable%20compression%20for%20Buildshed/windows.md). |

## Experiments

### Synthetic randomized corpus

macOS 27.2.1 arm64, Python 3.14.5; command-line zstd/lz4/brotli and Python gzip/bz2/lzma. Four deterministic inputs (source 252,000 B; repeated logs 785,000 B; random 1 MiB; gzip-wrapped random 1,048,914 B), four shuffled rounds each: **96/96 byte-exact and SHA-256 verified**. Ratios are compressed/input; time is ms/input. Inputs and complete results: [measurement notes](../research_notes/Portable%20compression%20for%20Buildshed/measurements.md), [generator](../research_notes/Portable%20compression%20for%20Buildshed/codec_bench.py), [raw JSON](../research_notes/Portable%20compression%20for%20Buildshed/codec_results.json).

| Input | gzip-6 ratio / ms | bzip2-9 | xz-6 | zstd-3 | LZ4 default | Brotli default |
|---|---:|---:|---:|---:|---:|---:|
| Repeated source | .0045 / .621 | .0016 / 27.034 | .0012 / 31.677 | .0006 / 9.537 | .0046 / 7.529 | .0005 / 18.172 |
| Repeated logs | .0041 / 1.937 | .0006 / 90.938 | .0005 / 101.306 | .0003 / 13.940 | .0041 / 11.876 | .0002 / 22.103 |
| Random | 1.0003 / 22.537 | 1.0050 / 106.018 | 1.0001 / 338.627 | 1.0000 / 19.509 | 1.0000 / 15.474 | 1.0000 / 332.325 |
| Already gzip | 1.0003 / 22.967 | 1.0047 / 104.591 | 1.0001 / 331.718 | 1.0000 / 17.896 | 1.0000 / 15.423 | 1.0000 / 543.354 |

Synthetic repetition is extreme. Configurations are not matched effort; CLI methods incur process/pipe costs, so timings do not rank algorithms or predict project workloads.

### Mixed project files, CLI-to-CLI

Three shuffled rounds, six codecs per file, **90/90 exact decodes**; median total encode/decode wall time includes process and pipe costs. Input: 20,935,483 B. If compressed output grew, original was retained.

| Config | Retained B | Encode ms | Decode ms |
|---|---:|---:|---:|
| zstd `--single-thread -3` | 7,336,184 | 144 | 83 |
| lz4 default | 10,381,106 | 165 | 102 |
| brotli `-q 6` | 7,173,000 | 292 | 99 |
| gzip `-6` | 8,906,883 | 511 | 109 |
| bzip2 `-9` | 7,379,454 | 1,915 | 643 |
| xz `-T1 -6` | 6,913,626 | 4,503 | 156 |

On this corpus xz saved 423 KB vs zstd at ~31× encode time; Brotli saved 163 KB at ~2× time. Presets are not equal-effort; do not extrapolate to multi-GB streams.

### Embedded zstd release check

macOS arm64 release linked only system libraries (`otool -L`), no `libzstd`; executable grew **1,524,640 → 2,024,080 B**. Four paired rounds per level, fresh copies of logs/source/random/precompressed inputs, release binary and concatenated source (**21,150,059 B**); executable and `buildshed unpack` ran with empty PATH. Independent CLI decode and byte restoration passed.

| Level | Retained B (both builds) | Prior clean median | Embedded clean median |
|---:|---:|---:|---:|
| 1 | 7,649,584 | 175 ms | 102 ms |
| 3 | 7,391,130 | 160 ms | 102 ms |
| 7 | 7,253,756 | 231 ms | 158 ms |
| 10 | 7,191,226 | 287 ms | 207 ms |

Warm single-host end-to-end times include verification/publication; not a codec speed ranking. Windows stream/security eligibility requires separate validation. Compression-off project-tree comparison (seed 251209, two paired runs including worktrees) matched stdout and surviving trees to `083d3bf`. Historical external-CLI context is in [compression.md](../docs/compression.md).
