# npm package cache

The npm cacache stores registry tarballs as individual files at
`content-v2/sha512/<2>/<2>/<remaining-124-hex>`. npm's index records references
to those blobs. Deleting a blob while retaining its index entry is a normal
cacache miss; npm can fetch the tarball again. The index itself must not be
removed or edited.

Automatic cleanup is intentionally limited to an explicitly project-local
`.npmrc` or explicit `npm_config_cache` cache and package-lock entries with SHA-512 integrity and the public
`registry.npmjs.org` URL. A candidate is one complete `aa/bb` content shard;
every contained blob must have a lockfile digest as its basename and hash to
that digest. The file is streamed with a 512 MiB cap. Global `~/.npm` caches
and default/shared cache settings are never considered. Cache index
records are intentionally untouched: cacache treats a referenced-but-missing
blob as a miss, so npm refetches it.
