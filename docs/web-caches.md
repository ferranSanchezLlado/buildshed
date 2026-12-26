# Node.js tool cache recognition

These rules intentionally recognize only project-local cache locations and
require an exact package key in the nearest `package.json` dependency,
devDependency, or optionalDependency map. A similarly named directory by
itself is not sufficient. `node_modules` is not required to be independently
eligible for removal; the nested cache is matched on its own. Nothing else inside
a `node_modules` is: it belongs to an installed package. Symlink safety
and keep rules remain enforced by the scanner/removal layer.

| Cache location | Required manifest evidence | Primary-source reference |
|---|---|---|
| `node_modules/.cache/babel-loader` | `babel-loader` | [babel-loader README](https://github.com/babel/babel-loader#options) |
| `node_modules/.cache/terser-webpack-plugin` | `terser-webpack-plugin` | [terser-webpack-plugin README](https://github.com/webpack-contrib/terser-webpack-plugin#cache) |
| `node_modules/.cache/webpack` | `webpack` | [webpack persistent cache docs](https://webpack.js.org/configuration/cache/) |
| `node_modules/.cache/eslint-loader` | `eslint-loader` | [eslint-loader README](https://github.com/webpack-contrib/eslint-loader#cache) |
| `node_modules/.cache/stylelint-webpack-plugin` | `stylelint-webpack-plugin` | [stylelint-webpack-plugin README](https://github.com/webpack-contrib/stylelint-webpack-plugin#cache) |
| `node_modules/.cache/storybook` | `storybook` | [Storybook cache configuration](https://storybook.js.org/docs/configure/overview) |
| `node_modules/.vite/deps/_metadata.json` | `vite` | [Vite dependency pre-bundling](https://vite.dev/guide/dep-pre-bundling.html) |

### `node_modules`: projects only

pnpm (`global/5`, `v11/*`), Yarn Classic (`yarn/global`) and Bun
(`install/global`) keep globally installed tools in a directory that looks
like a project. Its `node_modules` is protected as
`globally installed tools, not a project`. A custom `global-dir` of pnpm 10 or
older, `global-folder` of Yarn or `globalDir` of Bun is not recognized.

An unfinished `pnpm patch` keeps `node_modules`. `bun patch` leaves nothing to
tell it by, so run `bun patch --commit` before the edits are older than
`--older-than`, or add a `.buildshedkeep`.

Evalite's results in `node_modules/.evalite/` keep it, too: they are its only record of what
the language models answered.

### An npm install without a lockfile

Then only `node_modules/.package-lock.json`, npm's own record, knows the installed
versions. `clean` copies it to `.buildshed/saved/` before it deletes `node_modules/`,
which is a candidate only if:

- no lockfile of any package manager lies beside it;
- npm itself would still trust the record: every package directory is in it, none is
  missing, and none is newer than it. A tool that has created `node_modules/.cache` since
  the install made it out of date, so that install stays;
- beside the packages lie only hidden entries that npm and common tools make, such as
  `.bin/` and `.cache/`: no `.pnpm_patches/`, no `notes.txt`;
- linked packages lie inside the project, and none comes from a local archive, which may
  go with another output, or was put there by hand;
- `package.json` leads to each one, directly or through other packages. npm would not
  install those added with `--no-save` again, even if they need each other or are an
  optional peer.

`restore` prints the way back: the copy becomes `package-lock.json`, then
`npm install --package-lock=true`. Not `npm ci`, which refuses the copy (`EUSAGE`) if a
package has optional parts for other platforms: the record lists only this platform's.

### Bun, and npm 6 and older

Neither leaves a record in `node_modules/`, so the lockfile must name every package in it:

| Installer | Evidence |
|---|---|
| Bun, hoisted | The text lockfile `bun.lock` has an entry with the name of the directory, and the name and version in its `package.json`. One from a URL or repository counts by the name of the directory alone. Also `node_modules/` of a member, if `workspaces` lists it |
| npm 6 and older | `package-lock.json` or `npm-shrinkwrap.json` has the name of the directory with the `_resolved` and `_integrity` that npm wrote into its `package.json` |

A single other package or entry keeps `node_modules/`, as does one from a local archive or
directory. Only links to members of the workspace, or to a directory in the project that
the lockfile names, may be there. What a package bundles is not compared. The binary
`bun.lockb` is not read. Bun's isolated installs need `bun.lock` and the packages in
`node_modules/.bun/`.

**Checked with** Bun 1.2.23 and 1.5.0: Elysia, Supermemory with 8 members, and
carbon-components-svelte had the same files again after `clean` and the printed command
(with `--ignore-scripts`); Midday was only previewed. With npm 5.6.0 and 6.14.18, a small
project had the same versions again; PDF.js 2.6, Mocha 8.0 and Workbox 5.1 were only previewed.

### Turborepo and Angular

| Candidate | Evidence | Stays |
|---|---|---|
| `.turbo/cache/` | `turbo.json` or `turbo.jsonc` beside `.turbo`; the cache holds only task artifacts: `<16 hex digits>` plus `.tar.zst`, `-meta.json` or `-manifest.json` | The rest of `.turbo/`, such as the remote cache link in `config.json`, and task logs |
| `.angular/cache/` | `angular.json` beside `.angular`; a `.tsbuildinfo` under `<version>/<project>/`, written by `ng build` and `ng serve` with the esbuild-based builders (Angular 17 and later) | The rest of `.angular/` |

**Checked with Turborepo 2.11.17:** after deleting the cache and `dist/`,
`turbo run build` ran the task again and refilled the cache.
**With Angular CLI 22.3.2:** `ng build` recreated the cache that `ng cache clean`
also deletes whole. Caches of the older webpack builders do not match, nor does a
custom `cli.cache.path`.

### Deno's `node_modules/`

It needs `deno.lock` beside a `package.json`, `deno.json` or `deno.jsonc`, and
Deno's own `node_modules/.deno/.setup-cache.bin`. **Checked with Deno 2.9.9:**
installs from a `package.json` and from a `deno.json` both qualified, and
`deno install --frozen` restored a deleted one.

### Next.js: the whole `.next/`

| Requirement | Evidence |
|---|---|
| Project | `next` in `package.json` dependencies, and page source: a `page`, `layout` or `route` file (`.js`, `.jsx`, `.ts`, `.tsx`) under `app/` or `src/app/`, or any such script under `pages/` or `src/pages/`, at most four directories down |
| `next build` output | `BUILD_ID`, `routes-manifest.json`, `required-server-files.json` and `server/` |
| or `next dev` output (Next.js 16) | `dev/build-manifest.json` and `dev/server/` |

By default `next build` empties `.next/` itself, apart from its caches, dev
output and traces. Files put there by hand, or written by a server run from
`.next/standalone/`, do not survive a build either.

A deployed copy of `.next/standalone` holds the same markers but not the pages
it was built from, so it is kept. Its `app/` can exist and hold only data that
the pages read, such as posts, which is why the directory alone is not enough.
A static export (`output: "export"`) to `out/` matches
on its own; one to a custom `distDir` does not. Without a direct `next`
dependency, only `.next/cache/webpack` can match.

**Checked with Next.js 16.5.3:** default, `output: "export"` and
`output: "standalone"` builds, with Turbopack and webpack. After cleaning,
`next build` recreated `.next/`.

### Workspaces, stores and other frameworks

[Build outputs](build-caches.md) lists the evidence for each.

**Checked on real projects**, each cleaned and then restored with the printed command,
in some cases with `--ignore-scripts` added. Every installed version came back, and each
build wrote as many files as before, except where noted:

| Tool | Project |
|---|---|
| Yarn 3 cache, Next.js static export | tailwind-nextjs-starter-blog (1,083 archives, 168 MiB) |
| Yarn 4 unplugged packages | clipanion |
| npm and Yarn Classic workspaces | modernweb-dev/web (18 members, 59 MiB), metro. Yarn 3.8.7 and 4.12.0 in a small workspace |
| pnpm 12 workspaces | tRPC (53 members), Starlight (17), Vue (16). pnpm 8 to 11, and 8 and 11 with the hoisted linker, in a small workspace |
| pnpm 9.15.9, 10.33.4 and 11.29.1 store | defu |
| Rush 5.183, moon 2.6.10 | A project of one package |
| Nitro | nuxt/hackernews, SolidStart's basic template |
| VitePress, Docusaurus | vscode-theme-vitesse, Docusaurus's classic example |
| Storybook, React Router | intro-storybook-react-template, React Router's default template |
| Gatsby | gatsby-starter-blog, which needs `npm ci --legacy-peer-deps`. The new `.cache/` had one file fewer |
| wireit, Serverless 3 | wireit itself, aws-node-simple-http-endpoint |

With a pnpm store in the project, `node_modules/` is hard links into it. Sizes count
such a file once for each output, so both together free about half of what is shown.

### TypeScript: follow the cache setting, not the output directory

For example, a `tsconfig.json` can put incremental state somewhere other than
beside the sources:

```json
{
  "compilerOptions": {
    "incremental": true,
    "tsBuildInfoFile": "cache/build.tsbuildinfo"
  }
}
```

Buildshed considers **only `cache/build.tsbuildinfo`** under this configuration.
The metadata of TypeScript 5, 6 or 7 must name that output and a local root source whose
SHA-256 matches; for version 7, which uses another hash, only its form is checked. `cache/` itself, adjacent cache files from older configurations,
and emitted JavaScript are not authorized by this rule.

Buildshed reads JSONC configs (comments and trailing commas) and strict JSON
build info. Without `tsBuildInfoFile`, it checks TypeScript's default location:
beside the config, or under `outDir` with the relative path from `rootDir` back
to the config. For example, `outDir: "dist"` puts `tsconfig.tsbuildinfo` in
`dist/`; adding `rootDir: "src"` moves it back beside the config. The directories
recorded in the metadata must agree. Use project-relative literals. Buildshed
does not execute TypeScript, resolve `extends`, or infer an `outFile` layout.

For a nested cache path, put the setting in the nearest `tsconfig.json`
inside the scan root. Buildshed does not enumerate every named config or look
above the directory you asked it to scan.

**Checked with `tsc` 5.9.3:** In a disposable project, changing the setting to
`cache/build.tsbuildinfo` left an older `tsconfig.tsbuildinfo` beside the
config. Buildshed selected only the configured file. After cleanup, `tsc -p .`
recreated it byte-for-byte; the old file, source, and config were unchanged.

## A project-local npm download cache

Buildshed cleans an npm download cache only when the project's `.npmrc` points to a project-local directory. It leaves the global cache and the project's cache index alone.

The unit of cleanup is one `content-v2/sha512/aa/bb/` directory. Every blob in it must be a regular file, match its SHA-512 filename, and have a matching `package-lock.json` integrity entry for a public npm registry tarball. Verification streams at most 512 MiB per blob. A single unrecognized neighbor keeps the whole directory.

## Other tools

| Candidate | Evidence |
|---|---|
| `.parcel-cache` | Adjacent `package.json`, and `.parcelrc` or a dependency on `parcel`; cache contains `data.mdb` and `lock.mdb`. |
| `.next/cache/webpack` | Project `package.json`, one of `next.config.js`, `.mjs`, or `.ts`, `.next/BUILD_ID`, and cache `client-production/index.pack`. |
| `.phpunit.cache` | Adjacent `composer.json` and `phpunit.xml`, `phpunit.dist.xml` or `phpunit.xml.dist`; cache contains `test-results`. |
| `.jekyll-cache` | Adjacent `_config.yml`, and a `Gemfile` there or above; cache contains `.gitignore` and the `Jekyll/Cache/Jekyll--Cache` directory. |
| `tmp/cache/bootsnap/compile-cache-iseq` | Project `Gemfile.lock` and `config/boot.rb`; sibling `load-path-cache` file; at least one two-digit lowercase hexadecimal shard directory containing a regular 14-digit lowercase hexadecimal file. |
| `.dart_tool/build` | Project `pubspec.yaml`; cache contains `asset_graph.json` and `entrypoint/build.dart`. |
| `build/test_cache` | Project `pubspec.yaml` and `.dart_tool/package_config.json`; cache has `build/<32 lowercase hex>.cache.dill` or `.cache.dill.track.dill`. |

`.next/cache/webpack` counts only if the whole `.next/` does not match, and
`.dart_tool/build` only if `.dart_tool/` does not. Lint caches, `.phpunit.result.cache` and
unverified `*.tsbuildinfo` files are only listed for `REVIEW`, beside their project.
