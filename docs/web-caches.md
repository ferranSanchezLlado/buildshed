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

**TypeScript:** Purgo recognizes TypeScript 5 `.tsbuildinfo` beside a matching JSON config that enables `incremental` or `composite` and uses the default build-info path. A recorded root source hash must match a local source file. Unverified build-info files and lint caches remain review-only.

Package identities can be checked in the [npm registry](https://registry.npmjs.org/),
for example [babel-loader](https://registry.npmjs.org/babel-loader).
