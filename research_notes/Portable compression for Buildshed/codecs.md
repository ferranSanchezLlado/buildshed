# Compression formats: field notes

## Choose the storage boundary

For one opaque byte string, use a self-describing stream; ZIP, 7z, and tar are containers for entries/metadata (tar does not compress). DEFLATE is a codec, not a wrapper: zlib, gzip, and ZIP differ. Stream formats generally do not provide random access.

| Format | Evidence / tradeoff |
|---|---|
| DEFLATE | CPU/OS-independent; 32 KiB history ([RFC 1951](https://www.rfc-editor.org/rfc/rfc1951)); gzip wrapper/checksum differs from zlib ([RFC 1950](https://www.rfc-editor.org/rfc/rfc1950), [RFC 1952](https://www.rfc-editor.org/rfc/rfc1952)). |
| Zstandard | Standard stream; optional checksums/dictionaries; no random access ([RFC 8878](https://www.rfc-editor.org/rfc/rfc8878)). |
| Brotli | Byte stream, no random access; decoder window up to 16 MiB ([RFC 7932](https://www.rfc-editor.org/rfc/rfc7932)). |
| LZ4 / Snappy | Framed stream distinct from raw blocks; speed-oriented ([LZ4 frame](https://github.com/lz4/lz4/blob/dev/doc/lz4_Frame_format.md), [Snappy framing](https://github.com/google/snappy/blob/main/framing_format.txt)). |
| xz / LZMA2 | Ratio and memory tradeoff: xz manual cites ~9 MiB decoder memory at `-6`, ~65 MiB at `-9` ([manual](https://man.archlinux.org/man/core/xz/xz.1.en)); 7-Zip LZMA2 dictionary ranges from 256 KiB to 256 MiB ([method options](https://7zip.bugaco.com/7zip/MANUAL/cmdline/switches/method.htm)). |
| bzip2 | Stream format based on BWT/Huffman; also a ZIP method ([docs](https://sourceware.org/bzip2/docs.html)). |
| ZIP / 7z / tar | Entry metadata/multiple files; ZIP64 extends size limits ([APPNOTE](https://pkwaredownloads.blob.core.windows.net/pkware-general/Documentation/APPNOTE-6.3.9.TXT)); 7z supports solid groups ([format](https://7zip.bugaco.com/7zip/MANUAL/general/7z.htm)); tar archives but does not compress ([GNU tar](https://www.gnu.org/software/tar/manual/)). |

**Practical choice:** prefer gzip/DEFLATE when decoder ubiquity dominates; use zstd/LZ4 when the target application guarantees a decoder; choose xz/LZMA2 only when ratio justifies memory/restore cost. Format checksums detect accidental corruption, not tampering; authenticate separately if required. Codec levels do not define new formats, but dictionaries, windows, and extensions affect interoperability. RFC 8878 recommends 8 MiB decoder-window support; confirm target decoder limits.

## Benchmark discipline

Corpus composition, wrapper metadata, archive ordering, solid grouping, cache state, and tool startup change results. Compare representative individual files and populations; freeze versions/settings/order, record size, encode/decode time and peak memory, and verify hashes. Highly repetitive synthetic inputs or already-compressed-only corpora are misleading. Secondary examples: [7-Zip performance notes](https://7zip.bugaco.com/7zip/MANUAL/general/performance.htm), [mixed-corpus benchmark](https://github.com/ezyZip/best-archive-format-comparison), [pax reproducibility](https://www.nongnu.org/lzip/manual/tarlz_manual.html).
