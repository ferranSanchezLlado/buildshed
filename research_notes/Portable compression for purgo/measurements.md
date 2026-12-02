# Portable compression for purgo: measurements

## What the randomized benchmark measured

### Takeaway

On this Mac, all six available methods round-tripped every input. The mixed corpus demonstrates the expected tradeoff rather than one universal winner: gzip-6 was very fast in this run, xz-6/bzip2-9/Brotli-default got smaller outputs on highly repetitive inputs but cost more encode time, and all methods were effectively unable to shrink random or already-gzipped data. These are measurements of the listed implementations/configurations on this machine, not portable performance claims or a controlled comparison of algorithm limits.

### Cited Findings

- Environment: macOS 27.2.1, arm64, Python 3.14.5; command-line zstd, lz4, and brotli were present at `/opt/homebrew/bin/{zstd,lz4,brotli}`. Python `gzip`, `bz2`, and `lzma` supplied the standard-library implementations.
- Inputs were generated deterministically by the attached script (`random.Random(831245)`): repeated C-like source (252,000 bytes), repeated structured log lines (785,000 bytes), 1 MiB random bytes, and a 1,048,914-byte gzip stream containing random data. SHA-256s: source `822bb458b1deb40206ffe430f0ba0e39929fb323866cfc527c37a9fec830968c`; logs `29f965f5c7ec74fc566a8ce7e3bcc541e59f279374b9fb335bde9034529c8f44`; noise `14f0888a6aaff759bc656cf5cd57c9b4398725a1aacb04d018be391bbcbc8232`; already-gzip `6b02def84109731ea7159d52b84f52905761080fcf5f407640149fd82904ca57`.
- Four rounds per dataset; method order independently shuffled within every dataset/round with seeded RNG. Each row recorded compressed/input byte ratio, encode/decode wall time per input, and byte-for-byte plus SHA-256 verification. Reported values below are means of the four rounds. Time is milliseconds per entire input (not normalized throughput); ratios are output bytes/input bytes, lower is smaller.

| Input | Method/config | Ratio | Encode ms/input | Decode ms/input |
|---|---:|---:|---:|---:|
| source | gzip-6 | 0.0045 | 0.621 | 0.093 |
| source | bzip2-9 | 0.0016 | 27.034 | 0.982 |
| source | xz-6 | 0.0012 | 31.677 | 1.606 |
| source | zstd-3 | 0.0006 | 9.537 | 7.609 |
| source | lz4 default | 0.0046 | 7.529 | 5.801 |
| source | Brotli default | 0.0005 | 18.172 | 7.434 |
| logs | gzip-6 | 0.0041 | 1.937 | 0.221 |
| logs | bzip2-9 | 0.0006 | 90.938 | 3.222 |
| logs | xz-6 | 0.0005 | 101.306 | 4.814 |
| logs | zstd-3 | 0.0003 | 13.940 | 8.925 |
| logs | lz4 default | 0.0041 | 11.876 | 7.248 |
| logs | Brotli default | 0.0002 | 22.103 | 9.123 |
| random | gzip-6 | 1.0003 | 22.537 | 0.185 |
| random | bzip2-9 | 1.0050 | 106.018 | 50.412 |
| random | xz-6 | 1.0001 | 338.627 | 2.256 |
| random | zstd-3 | 1.0000 | 19.509 | 16.234 |
| random | lz4 default | 1.0000 | 15.474 | 15.610 |
| random | Brotli default | 1.0000 | 332.325 | 14.718 |
| already-gzip | gzip-6 | 1.0003 | 22.967 | 0.252 |
| already-gzip | bzip2-9 | 1.0047 | 104.591 | 50.847 |
| already-gzip | xz-6 | 1.0001 | 331.718 | 2.154 |
| already-gzip | zstd-3 | 1.0000 | 17.896 | 15.440 |
| already-gzip | lz4 default | 1.0000 | 15.423 | 13.969 |
| already-gzip | Brotli default | 1.0000 | 543.354 | 17.093 |
- Verification passed for all 96 rows (4 datasets × 6 methods × 4 rounds). No method was missing in this environment.
- Configurations intentionally represent conventional defaults rather than rigorously matched effort levels: Python gzip level 6, bzip2 level 9, xz preset 6; `zstd -3`; lz4 CLI default; Brotli CLI default. This is not a level-for-level or best-quality comparison. In particular, CLI methods incur process startup and pipe overhead on every encode and decode, while stdlib calls execute in-process; this biases short-input timing against the CLI tools. Very small compressed ratios on repeated text also reflect the synthetic inputs' extreme repetition and should not be generalized to ordinary source/log corpora.

### Inferences

- The repeated test content is deliberately compressible to an unrealistic degree; use this dataset to validate benchmark plumbing and illustrate tradeoffs, not to predict real project artifacts.
- Near-1 ratios on random/already-compressed payloads support a policy of avoiding recompression where format/content knowledge is available, but this run did not test a detector or end-to-end archive policy.
- External command process overhead materially limits conclusions about implementation throughput, especially for the small source/log inputs. Larger inputs and in-process bindings for external codecs would be needed for a fair speed comparison.

### Gaps

- No representative real project/source/log files were supplied; synthetic corpus findings do not establish expected project-wide savings.
- No version strings, larger-size scaling, repeated independent datasets, or matched speed/quality configurations were collected. CLI-version differences can change results.

## Reproduction

### Takeaway

The [generator](codec_bench.py) and [raw results](codec_results.json) are included alongside these notes. To rerun, use `python3 codec_bench.py` from this directory. The CLI benchmark methods require the respective programs; purgo itself does not.

- Encoders: `gzip.compress(..., compresslevel=6, mtime=0)`, `bz2.compress(..., compresslevel=9)`, `lzma.compress(..., format=FORMAT_XZ, preset=6)`, `zstd -q -3 -c`, `lz4 -q -c`, and `brotli -c`. Matching decoders were used and outputs compared byte-for-byte and by SHA-256.

### Inferences

- The seeded generator makes the byte inputs and schedule reproducible on Python versions with the same `random` behavior; timing is inherently machine/load/version dependent.

### Gaps

- Captured output here preserves aggregate and per-round measurements, but does not archive the system binaries themselves; re-run may differ with tool upgrades.
