# Portable compression for purgo/codecs

## What is a codec versus a container, and what are the practical differences?

### Takeaway
For one inactive byte string, a self-describing single-stream format (gzip, xz, zstd, Brotli, LZ4, etc.) is the simplest portability boundary. ZIP, 7z, and tar are archive/container formats intended to carry file metadata and/or multiple entries; tar itself does not compress. “Deflate” is the codec, while zlib, gzip, and ZIP are distinct wrappers/containers that can carry it.

### Cited Findings
- DEFLATE represents bytes using LZ77 matches and Huffman coding, with a maximum 32 KiB backward window; its RFC explicitly targets CPU/OS-independent interchange. — [RFC 1951](https://www.rfc-editor.org/rfc/rfc1951)
- zlib is a wrapper around DEFLATE with header flags and Adler-32 checksum; gzip has its own file wrapper around DEFLATE (RFC 1952). “gzip is not zip.” — [RFC 1950](https://www.rfc-editor.org/rfc/rfc1950); [GNU gzip format overview](https://www.gzip.org/)
- ZIP is an interoperable file-storage/transfer format: per-entry local headers and data, central directory, CRC-32, names and metadata; ZIP64 extends size/count fields beyond classic 32-bit/16-bit limits. — [PKWARE APPNOTE 6.3.9](https://pkwaredownloads.blob.core.windows.net/pkware-general/Documentation/APPNOTE-6.3.9.TXT)
- 7z is an open archive architecture, supporting multiple compression/filter/encryption methods and solid compression; LZMA/LZMA2 are common compression methods, not synonymous with the 7z container. — [7-Zip 7z format documentation](https://7zip.bugaco.com/7zip/MANUAL/general/7z.htm)
- Tar is an archive stream for file entries/metadata; `.tar.gz` conventionally means tar archive compressed with gzip, i.e. two layers. — [GNU tar manual](https://www.gnu.org/software/tar/manual/); [7-Zip manual example](https://7zip.bugaco.com/7zip/MANUAL/cmdline/switches/method.htm)
- Brotli defines a byte-stream format, not a file archive; its RFC explicitly does not provide random access. — [RFC 7932](https://www.rfc-editor.org/rfc/rfc7932)
- Zstandard is explicitly suitable for files, pipes, and streaming, but its format does not attempt random access. — [RFC 8878](https://www.rfc-editor.org/rfc/rfc8878)
- LZ4 has a native frame/file format as well as a lower-level block format; the frame provides framing/checksums. — [LZ4 CLI manual](https://github.com/lz4/lz4/blob/dev/programs/lz4.1.md); [LZ4 frame format](https://github.com/lz4/lz4/blob/dev/doc/lz4_Frame_format.md)
- Snappy’s raw block encoding and its chunked framing format are separate; framing includes identifiers and optional checksums. Snappy’s stated design favors speed over maximum compression. — [Google Snappy README](https://github.com/google/snappy/blob/main/README.md); [framing format](https://github.com/google/snappy/blob/main/framing_format.txt); [block format](https://github.com/google/snappy/blob/main/format_description.txt)
- bzip2 is a standalone stream/file compression format/tool based on Burrows-Wheeler transform and Huffman coding; it is also available as a ZIP compression method. — [bzip2 documentation](https://sourceware.org/bzip2/docs.html); [PKWARE APPNOTE, method 12](https://pkwaredownloads.blob.core.windows.net/pkware-general/Documentation/APPNOTE-6.3.9.TXT)

### Inferences
- If the stored object is a single opaque byte sequence and no filename/mtime/permissions are needed, archive metadata is usually unnecessary overhead and creates more format complexity.
- A “single file” may still mean either an opaque stream or one file entry in an archive. The first is better served by a stream codec wrapper; the second benefits from ZIP/7z/tar metadata only if restoration needs it.
- Random access is not implied by choosing a codec. Most stream formats need preceding history; select a documented indexed/block-based scheme if partial restore is a requirement.

### Gaps
- Exact support varies by library/tool versions and build options; there is no universal cross-platform matrix for every listed format.

## How do compression cost, restoration, platform reach, and levels compare?

### Takeaway
Codec choice is a resource/portability tradeoff, not a universal “best ratio” ranking. For durable inactive data, prioritize a broadly implemented decoder, bounded and documented decompression memory, integrity checking, and a tested restore path; compression level mainly affects encoder cost and may affect decoder memory for dictionary-based formats.

### Cited Findings
- gzip/DEFLATE levels conventionally run 1–9, trading compressor speed for size; DEFLATE has a bounded 32 KiB history window. — [OpenBSD gzip manual](https://man.openbsd.org/gzip.1); [RFC 1951](https://www.rfc-editor.org/rfc/rfc1951)
- zlib carries Adler-32 over uncompressed data; gzip uses its own wrapper/checksum (CRC-32 and input size per RFC 1952). zlib’s FLEVEL is informational, not required for decoding. — [RFC 1950](https://www.rfc-editor.org/rfc/rfc1950); [RFC 1952](https://www.rfc-editor.org/rfc/rfc1952)
- xz presets `-0`–`-9` change dictionary and memory. The xz manual gives `-6` decoder memory around 9 MiB and `-9` around 65 MiB; high settings can require much more, and multi-thread compression substantially increases memory. Decoder memory is determined by stream settings, so blindly using `-9` can impair restoration on low-memory devices. — [xz manual](https://man.archlinux.org/man/core/xz/xz.1.en)
- Zstd CLI defaults to level 3; levels 1–19 trade speed and memory for ratio, with 20–22 requiring `--ultra` and more memory. It supports a decompression memory limit (CLI default cap 128 MiB). — [Zstd CLI manual](https://github.com/facebook/zstd/blob/dev/programs/zstd.1.md)
- LZ4 CLI defaults to level 1; levels 1–12 trade speed for ratio while retaining fast decompression. CLI docs report typical >500 MB/s/core compression and multi-GB/s decompression, but these are implementation/benchmark claims rather than guarantees. — [LZ4 CLI manual](https://github.com/lz4/lz4/blob/dev/programs/lz4.1.md); [LZ4 project](https://lz4.org/)
- 7-Zip’s LZMA2 presets range from dictionary 256 KiB (level 1) to 256 MiB (levels 8–9) in the cited CLI manual; level 5 uses 32 MiB. Higher dictionary and solid-block settings raise extraction memory/latency. Solid mode can improve ratio by exploiting similarities across files, but makes individual extraction and damage isolation less convenient. — [7-Zip method switch manual](https://7zip.bugaco.com/7zip/MANUAL/cmdline/switches/method.htm)
- Brotli’s RFC specifies decoder window up to 16 MiB and says decompression is much faster than contemporary LZMA implementations; it does not define a random-access facility. — [RFC 7932](https://www.rfc-editor.org/rfc/rfc7932)
- ZIP’s interoperability depends on supported compression methods/extensions; method 0 stores and method 8 uses DEFLATE in common ZIP implementations, with ZIP64 needed for large entries/archives. — [PKWARE APPNOTE](https://pkwaredownloads.blob.core.windows.net/pkware-general/Documentation/APPNOTE-6.3.9.TXT); [Common ZIP Spec](https://commonzip.org/spec/)
- bzip2 and xz are widely available in Unix-like environments, while gzip/DEFLATE and ZIP have particularly broad ecosystem support; availability on a given embedded/mobile/runtime target must be checked rather than inferred from the format specification. — [GNU gzip](https://www.gzip.org/); [bzip2 docs](https://sourceware.org/bzip2/docs.html); [xz project](https://tukaani.org/xz/)
- Snappy is designed for high speed rather than high compression ratio; its framing is chunked and supports CRC-32C checksums. — [Google Snappy README](https://github.com/google/snappy/blob/main/README.md); [framing format](https://github.com/google/snappy/blob/main/framing_format.txt)
- LZ4 framing can include header/content checksums; raw blocks do not by themselves provide the same framing/integrity contract. — [LZ4 frame format](https://github.com/lz4/lz4/blob/dev/doc/lz4_Frame_format.md)
- Zstd optionally uses xxHash-64 checksums; the RFC notes compliant decoders may ignore informative fields, including checksum, so validate actual tool/library behavior and enable verification. — [RFC 8878](https://www.rfc-editor.org/rfc/rfc8878)

### Inferences
- “Can be decoded” and “can be decoded safely with constrained RAM” are separate portability criteria. Preserve decoder requirements/format parameters and test on the oldest/lowest-memory intended restore platform.
- For a single opaque payload, gzip is the compatibility-first baseline; zstd or LZ4 are reasonable when their decoder is guaranteed in the target application; xz/LZMA2 or 7z can suit ratio-first cases only if memory and extraction tradeoffs are acceptable.
- Keep independent checksums or authenticated integrity metadata if corruption/tampering detection matters. Compression checksums detect accidental corruption, not malicious modification.

### Gaps
- No benchmark-independent numerical ratios or speed rankings are asserted: results vary materially with corpus, implementation, version, settings, CPU, and thread count.
- “Mainstream” platform reach is qualitative here; specific target OS/runtime versions and available libraries were not supplied.

## How can corpus choice and reproducibility bias comparisons?

### Takeaway
Compression comparisons are highly corpus-dependent. Already-compressed media, office formats that internally use ZIP, duplicate files, repeated text, archive layout, solid grouping, and metadata can change rankings; report corpus composition and exact tool/settings, and verify exact round-trip restoration rather than relying on headline ratios.

### Cited Findings
- 7-Zip’s own manual warns that compression ratio results depend heavily on test data and publishes a comparison on only two specific application file sets. — [7-Zip performance manual](https://7zip.bugaco.com/7zip/MANUAL/general/performance.htm)
- 7z solid compression groups files and typically improves ratio, while limiting extraction flexibility and increasing the damage scope/need for recompression when updating. — [7-Zip method switch manual](https://7zip.bugaco.com/7zip/MANUAL/cmdline/switches/method.htm)
- A benchmark of a mixed ~55 MB home-folder corpus explicitly notes Office documents may barely compress under ZIP because DOCX/XLSX are ZIP containers themselves; it also treats single-stream formats by compressing a canonical tar, showing archive choice affects comparability. This is illustrative secondary evidence, not a universal measured result. — [Benchmark repository and methodology](https://github.com/ezyZip/best-archive-format-comparison)
- The same benchmark documents round-trip SHA-256 verification, repeated timing, exact settings, environment and raw-result publication as reproducibility measures. — [Benchmark repository](https://github.com/ezyZip/best-archive-format-comparison)
- Tar/pax metadata such as timestamps, ownership, file order, and extended headers can affect byte-for-byte archive reproducibility; tarlz documents one source of non-reproducibility in pax extended-header naming. — [tarlz manual](https://www.nongnu.org/lzip/manual/tarlz_manual.html)
- gzip headers can carry original filename and timestamp metadata; GNU gzip supports options that affect their preservation/creation. Such metadata can make independently generated compressed files differ even when decoded bytes match. — [RFC 1952](https://www.rfc-editor.org/rfc/rfc1952); [GNU gzip manual](https://www.gnu.org/software/gzip/manual/gzip.html)

### Inferences
- Separate the question “which encoding gives smallest bytes for this corpus?” from “which decoder is available and safe on restoration targets?”.
- Compare both one representative payload and a representative population. For many heterogeneous files, compare independent per-file compression against an archive/solid mode; do not compare a raw stream to an archive without counting wrapper, metadata, and naming overhead consistently.
- Freeze versions, levels, dictionaries, threads, metadata normalization, input ordering, and corpus hashes. Report compressed size plus encode/decode time and peak memory, and verify decoded bytes against cryptographic hashes.
- Avoid using only highly repetitive synthetic data or only already-compressed assets; stratify results by data class and include realistic production samples.

### Gaps
- No purgo corpus, target platforms, workload size distribution, or restoration latency constraints were provided, so a dataset-specific winner cannot be identified.
