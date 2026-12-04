# Node.js tool cache recognition

These rules intentionally recognize only project-local cache locations and
require an exact package key in the nearest `package.json` dependency,
devDependency, or optionalDependency map. A similarly named directory by
itself is not sufficient. `node_modules` is not required to be independently
eligible for removal; the nested cache is matched on its own. Symlink safety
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

Purgo considers **only `cache/build.tsbuildinfo`** under this configuration.
The TypeScript 5 metadata must name that output and a local root source whose
SHA-256 matches. `cache/` itself, adjacent cache files from older configurations,
and emitted JavaScript are not authorized by this rule.

The simple adjacent default (such as `tsconfig.tsbuildinfo` beside
`tsconfig.json`) is also supported. Purgo does not execute TypeScript, resolve
`extends`, or guess an implicit path relocated by `outDir` or `outFile`. Use
strict JSON and a project-relative literal for the explicit setting. An
unmatched file stays in place, even if its extension looks right.

For a nested cache path, put the setting in the nearest `tsconfig.json`
inside the scan root. Purgo does not enumerate every named config or look
above the directory you asked it to scan.

**Checked with `tsc` 5.9.3:** In a disposable project, changing the setting to
`cache/build.tsbuildinfo` left an older `tsconfig.tsbuildinfo` beside the
config. Purgo selected only the configured file. After cleanup, `tsc -p .`
recreated it byte-for-byte; the old file, source, and config were unchanged.

Package identities can be checked in the [npm registry](https://registry.npmjs.org/),
for example [babel-loader](https://registry.npmjs.org/babel-loader).
