# Windows native regular-file archival safeguards

## Which files are safe to archive, and when should a file be deferred or refused?

### Takeaway

Treat eligibility as a per-file decision based on handle-level identity/state and the features that an archive implementation can preserve. A regular unnamed data stream can be archived only after checking for alternate streams, links, special attributes/reparse behavior, and changes during the read; unsupported, inaccessible, or ambiguous cases should be deferred or refused individually, not used to disable operation on Windows as a whole.

### Cited Findings
- Windows files may have multiple named `$DATA` streams; the default stream is unnamed, and `FindFirstStreamW`/`FindNextStreamW` enumerate streams. File timestamps update when any stream changes, so last-write time alone cannot establish that all file content stayed stable. [File Streams](https://learn.microsoft.com/en-us/windows/win32/fileio/file-streams)
- Hard links are multiple paths to one file on the same volume; writes through any link are visible through all links. NTFS supports hard links, while other filesystems vary. A path-only archive can miss aliasing and its side effects; use file identity/link count where available, and defer/refuse if policy requires unique independent files. [Hard Links and Junctions](https://learn.microsoft.com/en-us/windows/win32/fileio/hard-links-and-junctions); [filesystem functionality comparison](https://learn.microsoft.com/mt-mt/windows/win32/fileio/filesystem-functionality-comparison)
- `FILE_ID_INFO` provides file identification; `FILE_BASIC_INFO.ChangeTime` represents metadata changes such as rename/attribute changes, unlike `LastWriteTime`, which relates to the underlying data stream. These are useful before/after race checks when obtained from an open handle, but not universal content proof: filesystem timestamp precision/support varies. [File Management Structures](https://learn.microsoft.com/en-us/windows/win32/fileio/file-management-structures); [FILE_BASIC_INFO](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_basic_info); [MS-FSA product behavior](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-fsa/4e3695bd-7574-4f24-a223-b4679c065b63)
- Attributes identify sparse files, reparse points, compressed files, offline files, and encrypted files. Sparse files contain holes; reparse points may redirect/virtualize path behavior; offline data may require provider retrieval; EFS is cryptographic per-file protection. Do not treat these as ordinary byte-stream files unless the archive explicitly preserves/handles the semantics; otherwise defer/refuse that file. [File Attribute Constants](https://learn.microsoft.com/en-us/windows/win32/fileio/file-attribute-constants); [File Encryption](https://learn.microsoft.com/en-us/windows/win32/fileio/file-encryption); [MS-FSCC File Attributes](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-fscc/ca28ec38-f155-4768-81d6-4bfeb8586fc9)
- `ReplaceFile` preserves attributes of the original file, including creation time, ACLs, and encryption attribute; creating a new output file instead may inherit permissions from its parent directory. Explicitly decide whether output should inherit destination ACLs or preserve source security metadata; do not silently assume source ACL preservation. [Moving and Replacing Files](https://learn.microsoft.com/en-us/windows/win32/fileio/moving-and-replacing-files); [SetNamedSecurityInfo](https://learn.microsoft.com/en-us/windows/win32/api/aclapi/nf-aclapi-setnamedsecurityinfoa)
- Windows supports UNC names such as `\\server\share\...`. Long-path behavior is opt-in for many Win32 APIs (manifest `longPathAware` plus system policy); extended paths use `\\?\` and UNC extended prefix `\\?\UNC\`. Path syntax/length failures should be localized to that item. [Maximum Path Length Limitation](https://learn.microsoft.com/en-us/windows/win32/fileio/maximum-file-path-limitation); [Naming Files, Paths, and Namespaces](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file)

### Inferences
- Before reading, open the target without following unexpected reparse points where possible; inspect attributes, stream enumeration, file ID, link count, size, and relevant times. Read from the handle, then re-query identity and change metadata; if identity/state changed, defer and retry rather than publish a potentially inconsistent archive entry.
- Refuse a file if it is a directory/device/reparse target, has unhandled named streams, is encrypted/sparse/compressed/offline without explicit support, cannot be read consistently, or policy disallows hard-link aliasing. Deferral is suitable for transient sharing violations, unavailable network/offline content, or concurrent mutation. Continue processing other files.
- Treat a UNC share as a potentially remote filesystem with distinct capabilities and failure semantics; do not infer local NTFS support from Windows host OS.

### Gaps
- Microsoft’s API documentation does not prescribe one universal archival eligibility policy or guarantee every filesystem exposes file IDs, link counts, and ChangeTime with equivalent semantics. Validate capabilities per volume/provider.

## How should publication avoid clobbering and handle crash/power loss?

### Takeaway

Publish to a uniquely named temporary sibling, flush its contents, then use an operation that fails if the final name already exists; use same-volume rename and `MOVEFILE_WRITE_THROUGH` where applicable. These improve safe publication but do not justify claiming universal atomicity or power-loss durability, especially for remote shares, other filesystems, controller caches, or directory-name metadata.

### Cited Findings
- `MoveFileExW` supports `MOVEFILE_WRITE_THROUGH`; documentation says the function does not return until the file is actually moved on disk, and specifically guarantees flush before return for a move performed as copy-and-delete. It has no effect with delayed-until-reboot. [MoveFileExW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-movefileexw)
- `MOVEFILE_REPLACE_EXISTING` explicitly permits replacing a destination, so it is incompatible with a no-clobber policy. The move API documentation does not promise a general atomic no-replace transaction; use a create-new/exclusive final-name primitive or handle collision without replacement. [MoveFileExW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-movefileexw); [Moving and Replacing Files](https://learn.microsoft.com/en-us/windows/win32/fileio/moving-and-replacing-files)
- `FlushFileBuffers` forces buffered information for a file handle to be written, but Windows file caching documentation notes sudden power loss can happen before flush; hardware can ignore flush requests. `FILE_FLAG_WRITE_THROUGH` asks for write-through behavior but cannot make noncompliant storage durable. [File Caching](https://learn.microsoft.com/en-us/windows/win32/fileio/file-caching); [CreateFile](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilea); [On/Off Assessments](https://learn.microsoft.com/en-us/windows-hardware/test/assessments/results-for-the-onoff-assessments)

### Inferences
- A robust pattern is create-new temp in destination directory, write and validate archive, flush file data, close, then publish with no-replace semantics. If rename cannot enforce no-clobber on the target filesystem, fail safely rather than fallback to overwrite.
- Communicate guarantees narrowly: successful API return is not an absolute power-cut guarantee for every file system, SMB server, storage stack, or device. Recovery should tolerate missing temp, partial prior output, and a final name absent after interruption.
- Make collision behavior per output: retain existing final output and report conflict; do not overwrite or abort unrelated files.

### Gaps
- Microsoft Learn does not give a universal, cross-filesystem guarantee that a newly published directory entry survives sudden power loss, nor a definitive atomic no-replace contract for every `MoveFileEx` target. Remote-server and hardware/controller behavior is outside the API guarantee.
