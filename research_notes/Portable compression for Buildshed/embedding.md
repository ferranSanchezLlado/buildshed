# In-process Rust codecs: build/runtime evidence

## Decision snapshot

| Requirement | Evidence |
|---|---|
| Standard zstd, no runtime executable/system library | Rust [`zstd`](https://docs.rs/crate/zstd/latest) default backend bundles C `libzstd`; streaming and bulk APIs. `pkg-config` instead links system libzstd; `vendored` forces bundled source. |
| Build portability | Bundled C needs target compiler/linker. `zstd-sys` documents CMake as a cross-compilation alternative (requires CMake); `bindgen` needs libclang, otherwise pre-generated bindings are used ([docs](https://docs.rs/crate/zstd-sys/latest)). |
| Pure Rust | [`ruzstd`](https://docs.rs/ruzstd/latest/ruzstd/) advertises complete decode and slower/less configurable encode, but its 0.9.1 [level rustdoc](https://docs.rs/ruzstd/latest/ruzstd/encoding/enum.CompressionLevel.html) labels Default/Better/Best `UNIMPLEMENTED`, conflicting with [README](https://github.com/KillingSpark/zstd-rs). Validate pinned version/levels. |
| Experimental zstd Rust backend | Current [`zstd` docs](https://docs.rs/crate/zstd/latest): Rust 1.89+, excludes `wasm32-unknown-unknown`, needs C compiler for x86-64 Unix assembly, slower in most benchmarks; experimental. |
| Different wire format | [`flate2`](https://docs.rs/crate/flate2/latest)/[`miniz_oxide`](https://docs.rs/miniz_oxide/latest/miniz_oxide/) provide DEFLATE/zlib/gzip, not zstd. |

**Keep build and runtime claims separate:** bundled C avoids PATH and runtime shared-library prerequisites, not native build tools or the platform ABI. Format interoperability does not guarantee every decoder supports every legal parameter; dictionaries need to travel with data, and window limits matter ([RFC 8878](https://www.rfc-editor.org/rfc/rfc8878.html)).

**Validation gap:** no complete target/feature matrix was independently established. Pin crate/features and native-build, round-trip, and cross-decode on each target (including checksum, concatenated frames, dictionaries, and window caps as applicable). `wasm32-unknown-unknown` exclusion does not imply all WASM targets fail.
