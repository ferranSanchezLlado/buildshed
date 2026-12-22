#!/bin/bash
# Rebuild the buildshed benchmark corpus on macOS: pinned shallow clones plus real build outputs.
# Usage: S=DIR make_corpus.sh [STEP]...   (default: every step in STEPS; "clone" must come first)
# DIR needs about 20 GB. Each command prints its exit status and logs to $S/logs; a failure stops nothing else.
# Needs the commands in TOOLS below, a JDK 17+ and Python 3.12. Installs nothing global.
# CMake, Ninja and Meson come from PyPI into $S/tools. Every cache stays in $S/cache, outside the corpus.
set -u
STEPS="clone rust js python native jvm swift terraform worktrees small"
TOOLS="git cargo node npm corepack uv python3 clang make swift terraform"
[ $# -gt 0 ] || set -- $STEPS
for s in "$@"; do
  case " $STEPS " in *" $s "*) ;; *) echo "unknown step: $s (steps: $STEPS)" >&2; exit 2;; esac
done
: "${S:?set S to a working directory with about 20 GB free}"
mkdir -p "$S" && S=$(cd "$S" && pwd) || exit 1
for t in $TOOLS; do command -v "$t" >/dev/null || echo "missing $t: the steps that use it will fail" >&2; done
C=$S/corpus; K=$S/cache; L=$S/logs
mkdir -p "$C" "$K" "$L"
export CARGO_HOME=$K/cargo RUSTUP_TOOLCHAIN=stable CARGO_INCREMENTAL=1
export npm_config_cache=$K/npm npm_config_ignore_scripts=true npm_config_audit=false npm_config_fund=false
export npm_config_store_dir=$K/pnpm-store PNPM_HOME=$K/pnpm-home XDG_CACHE_HOME=$K/xdg XDG_DATA_HOME=$K/xdg-data XDG_STATE_HOME=$K/xdg-state
export COREPACK_HOME=$K/corepack COREPACK_ENABLE_DOWNLOAD_PROMPT=0
export YARN_ENABLE_SCRIPTS=false YARN_GLOBAL_FOLDER=$K/yarn YARN_CACHE_FOLDER=$K/yarn/cache YARN_ENABLE_TELEMETRY=0
export PUPPETEER_SKIP_DOWNLOAD=1 PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 CYPRESS_INSTALL_BINARY=0
export UV_CACHE_DIR=$K/uv UV_PYTHON_DOWNLOADS=never
export GRADLE_USER_HOME=$K/gradle MAVEN_USER_HOME=$K/m2 CLANG_MODULE_CACHE_PATH=$K/clang
export CHECKPOINT_DISABLE=1 GIT_TERMINAL_PROMPT=0 CI=1
export JAVA_HOME=${JAVA_HOME:-$(/usr/libexec/java_home 2>/dev/null)}
export PATH=$S/tools/bin:$PATH
unset CARGO_TARGET_DIR VIRTUAL_ENV PYTHONDONTWRITEBYTECODE PYTHONPYCACHEPREFIX

# run NAME DIR CMD...: run in the corpus, log it, report the exit status, never abort the rest
run() { local n=$1 d=$C/$2 t=$SECONDS; shift 2; (cd "$d" && "$@") >>"$L/$n.log" 2>&1 </dev/null; local s=$?; echo "[$s] ${n} $((SECONDS-t))s: $*"; return $s; }

pins() { cat <<'PINS'
TypeScript microsoft/TypeScript fa381208a351c8293d38ea796aed80374e92b87a
abseil-cpp abseil/abseil-cpp c74b5eef58a62c50fff819c69773e93ef9afd356
astro withastro/astro 0101b4b7a77f747cfa61b72d4dcbe4b5ec2fd74d
babel babel/babel 3b0ad9e9b72dee3a787a06e994d31f990bdcf8cb
bat sharkdp/bat 4e78c0abd4c23af348396be3d15739d7038fbe0c
black psf/black c85984d355802c526312ae77000e5f30f1933706
commons-lang apache/commons-lang e5d236f2635b92a973b16da754bef559446bf6e0
cpython python/cpython 6df65997fd9727d4943e994f9a617c7e2d65cc2b
django django/django 75c356457b9c742933124e6dc2eb7422135c5c30
eslint eslint/eslint 5fb4d4699113c06cd1e8b352afba3c89690fdea2
express expressjs/express 43fca52d28a422c8be48fd489cbd4f2d6152bab6
fd sharkdp/fd d5e53849ce96ee1dd8a9a8daa50942bc820d7811
flask pallets/flask 49943b5a94413a530761350f04e896f76e8d620e
fmt fmtlib/fmt 3c181ab82609f552097c3b2eabab3a3fa8067fb7
gson google/gson e44a74aa314719656369f5f6773fe0d358f8a8cd
harfbuzz harfbuzz/harfbuzz 8b91135df759d0a43ae1774ca9a9f4d2e07eb7fd
inih benhoyt/inih 523093ea012a3591550a676f9d811557a1243ee0
kubernetes kubernetes/kubernetes 082d04543b443111b510412196c9ca31c757b9fd
prometheus prometheus/prometheus 1eaafd77dd4d30929f079f7313cd52d01a7a805a
redis redis/redis a4bb3543834eb6a0625fb77f182d424a7a05c1c0
requests psf/requests 76dfda3dbbe33933fa68700320ad889a3b97aa6a
ripgrep BurntSushi/ripgrep 3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f
rust rust-lang/rust a2a32e9dabe0a8d6c5df3dbbb09fb2ca5f0cb104
scikit-learn scikit-learn/scikit-learn 61cad40820005a40d734b0c6b35c4b09d8aafafb
small/anyhow dtolnay/anyhow cc48547d550d5af399e0eab1a09e4f302ed86f5e
small/attrs python-attrs/attrs 79a3d3605cb2efe72cd74058d5256b191353d1ca
small/blinker pallets-eco/blinker c3364059663df1ddce32799d6b1922af89a345f6
small/boxen sindresorhus/boxen a80972912972e74e6536a66a8dc4d5243efd4150
small/case-studies dtolnay/case-studies f12517786bda4c131c6ea485d90a82276b39030c
small/click pallets/click 656c391b60c93f2cb052967f7e9c66a8d678900d
small/conf sindresorhus/conf 4b4895551419a7aa162048b45a70cc605cc789df
small/cpy sindresorhus/cpy fc45cf03f8400d0a3fa6040c2f391cc7ddf630c8
small/del sindresorhus/del 69ffd71b2e84ce424179cd7547d0dff8c6b64881
small/dot-prop sindresorhus/dot-prop d5d11c71a70bfb643a45d22821ed6d284240fce5
small/dtoa dtolnay/dtoa 5a197b4105dc646536e7678b102f097ff4be7c72
small/execa sindresorhus/execa 6f856d55bd3ea8b3f240a7fc4502d2ac50697eec
small/globby sindresorhus/globby 65adddf6caaae5bffa4bfbc662dfe0572a1acaf9
small/got sindresorhus/got 4167819633e1f340d1279e35a9996676dcbbc35f
small/httpie httpie/cli 5b604c37c6c67e18e7c3e9aee6c88a8c22b98345
small/idna kjd/idna afd11ea4d4be2164a64a948dfc335f478495f864
small/indoc dtolnay/indoc 7eb448185998a8afd5926658a02ceb72c45f29b0
small/inherent dtolnay/inherent bae3af20081a986b4f74239e8ef6638d1be751d0
small/itoa dtolnay/itoa 9339ca99a43c550b5ee36e2afe524d1c90413461
small/itsdangerous pallets/itsdangerous 672971d66a2ef9f85151e53283113f33d642dabd
small/jinja pallets/jinja b09c8735acaa4c2672efd24a254c417c161c0ded
small/log-update sindresorhus/log-update 1ca3b0681c93ca119130de56996dba487a4c8b58
small/markupsafe pallets/markupsafe 4e111271b1494995708a9e878a10829b5e10c7ba
small/meow sindresorhus/meow 1f3ec6cfd29a2df43ad637023be57001db49c410
small/monostate dtolnay/monostate 5aedb65b5ebca80221def66076f1af157b139b10
small/open sindresorhus/open 41511103abd932225b605b8e7f9e565cc180b1b6
small/ora sindresorhus/ora 413994cb92cc3e895203ac02dae7aa7b75c01e76
small/p-queue sindresorhus/p-queue 7f272ab5ff2254c0dc2537b7977e88ede1cd55e8
small/packaging pypa/packaging 6d717f61c220a9369ecfeb03a18e9d05d88ef8d0
small/paste dtolnay/paste 6a302522990cbfd9de4e0c61d91854622f7b2999
small/platformdirs tox-dev/platformdirs 17cc55352f7b0392be5ef000e87e70afb51692fb
small/pluggy pytest-dev/pluggy 0484f3b0ac17c056a1ddcb0edf1cde924146b63f
small/proc-macro2 dtolnay/proc-macro2 d1de9ba2366bdf35f2959ac7cc478fe5bfb556b7
small/quote dtolnay/quote ce5be8628e876aae92a8fd6dcaa30ed3957450bf
small/ryu dtolnay/ryu 75f9e707e77c89717ffb9c2a01fe2c28a016cc82
small/semver dtolnay/semver 9e60e4c214ce1d6df47e0db031eb5bf9453789d4
small/six benjaminp/six c8e394065cd541a16c040515dc0afb85cf22a7c3
small/thiserror dtolnay/thiserror 03042ace0b96464ee6a5798763cda772a06b1259
small/tomli hukkin/tomli 43a86ade8b795c6ef9b4ec53372a607cd1ed426f
small/unicode-ident dtolnay/unicode-ident af52e0d5559b264be031e00755ce1f98847501d1
small/werkzeug pallets/werkzeug 0f43c6ebd426039e4b99ec22535c2c8a2ec2f69f
spring-petclinic spring-projects/spring-petclinic 3be767b4d6ebde5e331302c546d31a3e6884737c
swift-argument-parser apple/swift-argument-parser 56a2bc5f22e05cce8d3dfddda6112bd7aca01141
terraform-google-network terraform-google-modules/terraform-google-network 42394da38ac040c7486308a76f5cbdc5491b5780
tokio tokio-rs/tokio 5fb19a83dcd29e63fbd1c185c3a478607b67bd67
vite vitejs/vite e911e790d353f6849e5861cdea657f1ced694362
zstd facebook/zstd 960cfc1f90fdef9bd84582ac76b59df06d3d02fd
PINS
}
clone_one() {
  [ -d "$C/$1/.git" ] && git -C "$C/$1" rev-parse -q --verify HEAD >/dev/null && return
  mkdir -p "$C/$1" && cd "$C/$1" && git init -q -b main . \
    && git fetch -q --depth 1 "https://github.com/$2" "$3" && git checkout -q -B main FETCH_HEAD && echo "cloned $1" || echo "FAILED clone $1"
}
do_clone() { export -f clone_one; export C; pins | xargs -P 10 -L1 bash -c 'clone_one "$0" "$1" "$2"'; }

do_rust() {
  run ripgrep ripgrep cargo build --locked; run ripgrep ripgrep cargo build --locked --release
  run fd fd cargo build --locked; run fd fd cargo build --locked --release
  run bat bat cargo build --locked; run bat bat cargo build --locked --release
  run tokio tokio cargo build --workspace; run tokio tokio cargo build --release -p tokio --features full
}
do_js() {
  run express express npm install --ignore-scripts
  run eslint eslint npm install --ignore-scripts
  run vite vite corepack pnpm install --frozen-lockfile --ignore-scripts
  run astro astro corepack pnpm install --frozen-lockfile --ignore-scripts
  run babel babel corepack yarn install --mode=skip-build
}
venv() { run "$1" "$1" uv venv -q --python 3.12 .venv; }
do_python() {
  venv flask; run flask flask uv pip install -q -e . pytest mypy ruff
  run flask flask .venv/bin/python -m pytest -q; run flask flask .venv/bin/mypy src; run flask flask .venv/bin/ruff check
  venv requests; run requests requests uv pip install -q -e . pytest mypy ruff
  run requests requests .venv/bin/python -m pytest -q tests/test_structures.py tests/test_hooks.py; run requests requests .venv/bin/ruff check
  venv black; run black black uv pip install -q -e . pytest mypy ruff
  run black black .venv/bin/python -m pytest -q tests/test_ranges.py; run black black .venv/bin/mypy src/black
  run black black .venv/bin/python -m compileall -q src tests
  # The usual data stack; scikit-learn itself is not compiled.
  venv scikit-learn; run scikit-learn scikit-learn uv pip install -q numpy scipy pandas matplotlib pyarrow jupyterlab scikit-learn sympy ruff
  run scikit-learn scikit-learn .venv/bin/python -m compileall -q -j 8 .venv/lib sklearn; run scikit-learn scikit-learn .venv/bin/ruff check sklearn
}
do_native() {
  [ -x "$S/tools/bin/cmake" ] || { uv venv -q --python 3.12 "$S/tools"; uv pip install -q --python "$S/tools/bin/python" cmake ninja meson; }
  run fmt fmt cmake -B build -G Ninja -DCMAKE_BUILD_TYPE=Debug; run fmt fmt cmake --build build -j 8
  run abseil abseil-cpp cmake -B build -DCMAKE_CXX_STANDARD=17 -DABSL_PROPAGATE_CXX_STD=ON; run abseil abseil-cpp cmake --build build -j 8
  run redis redis make -j8 MALLOC=libc
  run zstd zstd make -j8
  run inih inih meson setup builddir; run inih inih meson compile -C builddir
  run harfbuzz harfbuzz meson setup build -Dtests=disabled -Ddocs=disabled --wrap-mode=nodownload; run harfbuzz harfbuzz meson compile -C build
}
do_jvm() {
  run petclinic spring-petclinic ./mvnw -B -q -Dmaven.repo.local="$K/m2/repository" -DskipTests -Dcheckstyle.skip package
  run petclinic spring-petclinic ./gradlew --no-daemon -q classes testClasses
  local mvn; mvn=$(ls -d "$K"/m2/wrapper/dists/apache-maven-*/*/bin/mvn "$K"/m2/wrapper/dists/apache-maven-*/*/*/bin/mvn 2>/dev/null | head -1)
  run commons-lang commons-lang "$mvn" -B -q -Dmaven.repo.local="$K/m2/repository" -Drat.skip test-compile
  run gson gson "$mvn" -B -q -Dmaven.repo.local="$K/m2/repository" -pl gson,extras -am -DskipTests test-compile
}
do_swift() {
  run swift swift-argument-parser swift build --product math --cache-path "$K/swiftpm"; run swift swift-argument-parser swift build --product math -c release --cache-path "$K/swiftpm"
}
do_terraform() { run terraform terraform-google-network terraform init -backend=false -input=false; }
do_worktrees() {
  local r=django i g="git -c user.name=bench -c user.email=bench@example.invalid"
  run worktrees $r python3 -m compileall -q django
  for i in 01 02 03 04 05 06 07 08 09 10; do
    [ -d "$C/django-worktrees/wt-$i" ] || run worktrees $r git worktree add -q -b "bench-$i" "../django-worktrees/wt-$i"
    case $i in
      02|05) run worktrees django-worktrees/wt-$i sh -c "echo change-$i > bench.txt; git add bench.txt; $g commit -q -m 'bench commit $i'";;
      03|06) run worktrees django-worktrees/wt-$i sh -c "echo '# dirty' >> README.rst";;       # modified tracked file
      07) run worktrees django-worktrees/wt-$i sh -c "echo scratch > untracked-notes.txt";;    # untracked file
      08) run worktrees $r git worktree lock "../django-worktrees/wt-$i";;
      09) run worktrees django-worktrees/wt-$i git checkout -q --detach;;
      04|10) run worktrees django-worktrees/wt-$i python3 -m compileall -q django;;            # clean, with ignored output
    esac
  done
}
do_small() {
  local d n
  for d in "$C"/small/*/; do n=${d%/}; n=${n##*/}
    if [ -f "$d/Cargo.toml" ]; then run small "small/$n" cargo check -q
    elif [ -f "$d/package.json" ]; then run small "small/$n" npm install --ignore-scripts --omit=dev --no-package-lock
    else run small "small/$n" python3 -m compileall -q .; fi
  done
}
for s in "$@"; do "do_$s"; done
