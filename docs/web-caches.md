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

The `.cache/<name>` entries are an explicit table, not a rule that generates
paths from arbitrary dependencies. `tsconfig.tsbuildinfo` and lint caches
remain review-only; project configuration, source files, and build outputs
are not included. Other frameworks are omitted unless their cache signature
and ownership can be established reliably.

Package identities can be checked in the [npm registry](https://registry.npmjs.org/),
for example [babel-loader](https://registry.npmjs.org/babel-loader).
