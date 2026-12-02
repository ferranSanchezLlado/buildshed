# Portable in-process Rust compression/decompression

## What in-process choices avoid a `zstd` executable on `PATH`?

### Takeaway
For standard Zstandard framing with a mature encoder/decoder and no runtime executable dependency, `zstd` is the established choice: its default backend compiles bundled C `libzstd` into the application. Pure-Rust options exist, but `ruzstd`'s current encoder-level documentation has implementation-status caveats; do not assume advertised levels are fully implemented without checking the pinned version.

### Cited Findings
- The `zstd` crate is a Rust binding and provides streaming `Read`/`Write`, one-shot/bulk and convenience APIs; its example invokes `zstd::stream::copy_encode` and `copy_decode` in-process. [zstd crate docs](https://docs.rs/crate/zstd/latest)
- `zstd` defaults do not list `pkg-config` as enabled; `pkg-config` explicitly links a system-installed libzstd, while `vendored` forces building bundled source. The build README says Cargo builds the bundled C library and links it. Thus the usual default avoids requiring system libzstd at runtime, whereas `pkg-config` is not a self-contained option. [zstd crate docs](https://docs.rs/crate/zstd/latest)
- `zstd-sys` provides C bindings. Its `cmake` feature selects upstream CMake files instead of `cc` and docs say this handles cross-compilation better (requires CMake); `no_asm` disables x86-64 assembly. `bindgen` is optional and requires libclang; pre-generated bindings are included. [zstd-sys docs](https://docs.rs/crate/zstd-sys/latest)
- Newer `zstd` 0.14 docs list an experimental `rust-backend`, substituting `libzstd-rs-sys`, a Rust port that exports the same `ZSTD_*` functions. Docs say it requires Rust 1.89+, needs a C compiler on x86-64 Unix for one assembly file, does not build for `wasm32-unknown-unknown`, is slower in most benchmarks, and leaves C-build features without effect. [zstd crate docs](https://docs.rs/crate/zstd/latest)
- `ruzstd` describes itself as a pure-Rust RFC 8878 implementation with complete decompression and usable but slower/less configurable compression. API includes `decoding::StreamingDecoder`/`FrameDecoder` and `encoding::compress`/`compress_to_vec`. [ruzstd docs](https://docs.rs/ruzstd/latest/ruzstd/) [upstream README](https://github.com/KillingSpark/zstd-rs)
- `flate2` and `miniz_oxide` implement DEFLATE/zlib/gzip, not Zstandard. `flate2`'s default `rust_backend` uses pure-Rust miniz_oxide without a C compiler; it is an alternative only if changing the wire format is acceptable, not a zstd-compatible substitute. [flate2 docs](https://docs.rs/crate/flate2/latest) [miniz_oxide docs](https://docs.rs/miniz_oxide/latest/miniz_oxide/)

### Inferences
- “No PATH” means avoiding child-process invocation, not necessarily avoiding native code: default `zstd` does the former while compiling and statically linking its own C implementation.
- If pure Rust/no C build toolchain is a hard requirement, assess `ruzstd` first for the needed target and exact level behavior. If high performance and broad target maturity matter more, default bundled `zstd` is the pragmatic starting point.

### Gaps
- Exact target-by-target support matrix for the currently pinned `zstd`/`zstd-sys` and `ruzstd` releases was not independently enumerated; validate actual Cargo builds on each requested target.

## Which features, build-time/runtime distinctions, and cross-target constraints matter?

### Takeaway
Cargo feature selection determines whether the application builds bundled native C, links an installed library, or uses the experimental Rust port. These are build/link-time choices; the normal bundled mode does not shell out to `zstd` at runtime. Cross-compiling the C backend is feasible but toolchain-dependent; `cmake` is explicitly documented as the better-cross-compilation path.

### Cited Findings
- `zstd` feature table: defaults include `legacy`, `arrays`, `zdict_builder`; optional features include `zstdmt`, `thin`, `no_asm`; acquisition/build features are `pkg-config`, `vendored`, and `cmake`. `pkg-config` uses system libzstd; `vendored` forces bundled source; `cmake` requires CMake and is documented as handling cross-compilation better. [zstd crate docs](https://docs.rs/crate/zstd/latest)
- The `bindgen` feature generates bindings at build time and requires libclang; otherwise the crate uses pre-generated bindings. [zstd crate docs](https://docs.rs/crate/zstd/latest)
- Rust backend specifics and limits: Rust 1.89+, no `wasm32-unknown-unknown`, C compiler needed on x86-64 Unix for assembly; C-specific features have no effect. It remains described as experimental. [zstd crate docs](https://docs.rs/crate/zstd/latest)
- `ruzstd` docs expose `no_std` support by default, with `std` behind a feature (the exact feature table should be checked for the pinned version); API uses `ruzstd::io` in streaming examples. [ruzstd docs](https://docs.rs/ruzstd/latest/ruzstd/)
- RFC 8878 defines a platform-independent format and says frames may be concatenated; each frame independently decompresses, and concatenated frame outputs concatenate. It also recommends decoder support for up to 8 MB windows for interoperability, while allowing local resource limits. [RFC 8878 §3, §3.1, §3.1.1.1.2](https://www.rfc-editor.org/rfc/rfc8878.html)

### Inferences
- Bundled C removes a runtime shared-library/CLI prerequisite but may require a compatible target C compiler and linker at build time; a deployable artifact still depends on the platform's ordinary runtime ABI.
- `pkg-config` is contrary to a “portable standalone binary” goal unless the system dependency is guaranteed. `vendored` can force bundled source when dependency feature unification would otherwise select system linking.
- For WASM, distinguish targets: the Rust port's documented exclusion is specifically `wasm32-unknown-unknown`; it does not prove all WASM targets fail. The C backend has a `no_wasm_shim` feature for toolchains already providing a C standard library.

### Gaps
- No primary-source CI matrix was captured to list all supported OS/architecture triples or prove all combinations of `cmake`, `vendored`, and wasm options. Confirm with target-specific builds.

## What compression levels and RFC/frame compatibility can be expected?

### Takeaway
Zstandard compression levels tune the encoder and do not define separate incompatible formats: compliant frames follow RFC 8878 and can be decoded across implementations, subject to supported frame parameters, dictionaries, and memory limits. `ruzstd` advertises five coarse levels, but the latest rustdoc marks several as `UNIMPLEMENTED`, conflicting with its README; treat encoder level support as uncertain until tested at the exact locked release.

### Cited Findings
- The zstd wrapper takes an integer compression level (for example `copy_encode(reader, writer, level)`), and its underlying zstd library supplies level semantics; use levels supported by the linked implementation and avoid assuming the same level gives identical bytes or ratio across implementations. [zstd crate docs](https://docs.rs/crate/zstd/latest)
- Upstream `ruzstd` README lists `Uncompressed`, `Fastest` (roughly zstd 1), `Default` (~3), `Better` (~7), and `Best` (~11), and says it supports checksums and dictionaries. [ruzstd upstream README](https://github.com/KillingSpark/zstd-rs)
- In the current `ruzstd` 0.9.1 rustdoc, `CompressionLevel` has those five variants, with approximate mappings for Fastest/Default/Better/Best, but the `Default`, `Better`, and `Best` variant descriptions explicitly say `UNIMPLEMENTED`. This conflicts with README's support listing and is a reason to run round-trip/interoperability tests rather than infer actual encoder support. [ruzstd CompressionLevel docs](https://docs.rs/ruzstd/latest/ruzstd/encoding/enum.CompressionLevel.html)
- RFC 8878 specifies a frame format, not a fixed compressor level range. A frame includes magic, header, blocks, and optional checksum; a compliant compressor must emit conforming data but need not support every option. A compliant decompressor must decode at least one valid parameter set and may return an explicit error for unsupported parameters. [RFC 8878 §3–3.1](https://www.rfc-editor.org/rfc/rfc8878.html)
- RFC 8878 says concatenated frames decode as concatenated content; dictionaries are referenced by optional dictionary ID and may be necessary to decode a frame. Window sizes can be very large in the format, but 8 MB decoder support and encoder windows no larger than 8 MB are recommended for interoperability. [RFC 8878 §3.1, §3.1.1.1.2–3](https://www.rfc-editor.org/rfc/rfc8878.html)
- `flate2` supports only deflate, zlib, and gzip framing; miniz_oxide is a pure-Rust DEFLATE/zlib implementation. Neither reads/writes RFC 8878 zstd frames. [flate2 docs](https://docs.rs/crate/flate2/latest) [miniz_oxide docs](https://docs.rs/miniz_oxide/latest/miniz_oxide/)

### Inferences
- For ordinary data without custom dictionaries or unusually large windows, zstd encoder outputs from different levels/implementations are intended to remain standards-compatible; exact compressed bytes and compression ratio are not portable invariants.
- For cross-implementation durability, test corpus frames generated at the selected level with all intended decoders, include checksum and concatenated-frame cases if used, and explicitly configure/test dictionary availability and window caps.
- “RFC compatibility” does not guarantee every decoder supports every legal feature: RFC itself permits compliant decoders to implement a subset and reject unsupported parameters.

### Gaps
- The latest `ruzstd` README and rustdoc disagree about supported encoder variants; no code-level test was run here to resolve whether the doc markers are stale or the advertised variants are not working in release 0.9.1.
- No empirical interoperability matrix was collected for frames created with newer zstd features, legacy frames, dictionary modes, or unusually large windows.
