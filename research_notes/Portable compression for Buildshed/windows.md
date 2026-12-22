# Windows file eligibility and publication: evidence

## Per-file checks

Only archive an ordinary unnamed data stream after validating identity/state and supported metadata. Defer/refuse ambiguous files individually; Windows as a whole is not the unit of eligibility.

| Concern | Evidence and consequence |
|---|---|
| Alternate streams | NTFS can hold named `$DATA` streams; enumerate with `FindFirstStreamW`/`FindNextStreamW`. Last-write time alone cannot detect every stream change ([Microsoft](https://learn.microsoft.com/en-us/windows/win32/fileio/file-streams)). |
| Links and races | Hard links alias one file. Use handle-level file ID/link count and recheck state; `FILE_ID_INFO`, `ChangeTime`, and last-write have filesystem-dependent limits ([hard links](https://learn.microsoft.com/en-us/windows/win32/fileio/hard-links-and-junctions), [structures](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_basic_info)). |
| Special attributes | Sparse, reparse, offline, encrypted, or compressed files need explicit handling; otherwise defer/refuse ([attributes](https://learn.microsoft.com/en-us/windows/win32/fileio/file-attribute-constants), [EFS](https://learn.microsoft.com/en-us/windows/win32/fileio/file-encryption)). |
| Security | A new output may inherit parent ACLs; `ReplaceFile` preserves original attributes. Decide policy explicitly ([replace](https://learn.microsoft.com/en-us/windows/win32/fileio/moving-and-replacing-files), [security API](https://learn.microsoft.com/en-us/windows/win32/api/aclapi/nf-aclapi-setnamedsecurityinfoa)). |
| Paths / shares | UNC and extended paths have distinct constraints; local NTFS behavior cannot be inferred for a remote share ([path limits](https://learn.microsoft.com/en-us/windows/win32/fileio/maximum-file-path-limitation), [namespaces](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file)). |

Implementation direction: open without following unexpected reparse points where possible; inspect streams, IDs, links, attributes and size; read via handle and re-query before publication. Continue other files after an item-specific failure. Capabilities vary by volume/provider.

## No-clobber publication limits

Create a unique temporary sibling, write/validate, flush, then publish with same-volume **no-replace** semantics. `MoveFileExW` supports `MOVEFILE_WRITE_THROUGH`, but `MOVEFILE_REPLACE_EXISTING` permits overwrite and docs do not promise universal atomic no-replace semantics ([MoveFileExW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-movefileexw)). `FlushFileBuffers` and write-through improve persistence but hardware may ignore flushes and directory-entry durability is not universal ([caching](https://learn.microsoft.com/en-us/windows/win32/fileio/file-caching)). On collisions retain existing output; if target filesystem cannot guarantee no-clobber, fail safely. No universal power-loss or remote-share guarantee is established.
