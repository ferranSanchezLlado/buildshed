# Portable compression for Buildshed: measurements

## Randomized synthetic benchmark

**Result:** all 6 methods round-tripped all inputs. Gzip-6 was fastest in this run; xz-6/bzip2-9/Brotli default were smaller on extreme repetition but slower. Random/already-gzipped inputs barely shrank. One-host configurations—not portable rankings.

**At a glance:** 4 synthetic inputs × 6 methods × 4 rounds = **96 verified round trips**. Ratios below 1 are smaller; timings are milliseconds per input. The highly repetitive text is illustrative, not representative.

- Environment: macOS 27.2.1 arm64, Python 3.14.5; CLI zstd/lz4/brotli; Python gzip/bz2/lzma.
- Inputs were generated deterministically by the attached script (`random.Random(831245)`): repeated C-like source (252,000 bytes), repeated structured log lines (785,000 bytes), 1 MiB random bytes, and a 1,048,914-byte gzip stream containing random data. SHA-256s: source `822bb458b1deb40206ffe430f0ba0e39929fb323866cfc527c37a9fec830968c`; logs `29f965f5c7ec74fc566a8ce7e3bcc541e59f279374b9fb335bde9034529c8f44`; noise `14f0888a6aaff759bc656cf5cd57c9b4398725a1aacb04d018be391bbcbc8232`; already-gzip `6b02def84109731ea7159d52b84f52905761080fcf5f407640149fd82904ca57`.
- Four shuffled rounds/dataset; values are means. Ratio=output/input; time=ms/input. Byte and SHA-256 verification.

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
- All 96 rows verified; no method missing.
Configurations: gzip-6, bzip2-9, xz-6, `zstd -3`, default LZ4/Brotli; not matched-effort. CLI startup/pipes bias short-input timings; extreme repetition makes text ratios unrealistic.

## Reproduce

[Generator](codec_bench.py) and [raw results](codec_results.json); run `python3 codec_bench.py`. CLI methods require their tools; buildshed does not.

- Encoders: `gzip.compress(..., compresslevel=6, mtime=0)`, `bz2.compress(..., compresslevel=9)`, `lzma.compress(..., format=FORMAT_XZ, preset=6)`, `zstd -q -3 -c`, `lz4 -q -c`, and `brotli -c`. Matching decoders were used and outputs compared byte-for-byte and by SHA-256.
