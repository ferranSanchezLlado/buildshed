# Python ecosystem coverage

## Snapshot

Source: [Hugo van Kemenade's top-pypi-packages dataset](https://hugovk.github.io/top-pypi-packages/top-pypi-packages-30-days.min.json), fetched 2026-12-01 07:40:47 UTC (HTTP `Last-Modified`: 2026-12-01 06:59:17 UTC; ETag `6b0e7045-c04b6`).
The source reports `download_count` per project for the trailing 30 days (not unique users or installs). The ranking below matches the first 100 rows of that captured JSON; counts are snapshot values and will change.

## Top 100 snapshot

Package popularity is context, not a deletion signal. Installed packages, environments, and package data are preserved. **Exception:** project-local pip wheel-cache entries from validated public PyPI origins can qualify; see [pip wheel cache rule](python-caches.md).

Corpus validation: 3,000 actual projects from [top-PyPI ranking](https://hugovk.github.io/top-pypi-packages/top-pypi-packages-30-days.min.json), names in [`pypi-corpus.txt`](pypi-corpus.txt): 2,959 projects had wheels; 926,139 real wheel filenames, 926,061 matching basic filename shape. This validates package-name/filename coverage, not per-wheel cleanup compatibility; see [cache evidence and limits](python-caches.md).

### Ranks 1–50 · dependencies, HTTP, serialization, runtime

| Rank | PyPI project | 30-day downloads |
|---:|---|---:|---|
| 1 | boto3 | 2441414355 |
| 2 | packaging | 1960895939 |
| 3 | typing-extensions | 1796281977 |
| 4 | certifi | 1718791262 |
| 5 | idna | 1693170010 |
| 6 | urllib3 | 1580136593 |
| 7 | charset-normalizer | 1527784869 |
| 8 | requests | 1475670244 |
| 9 | cryptography | 1361212430 |
| 10 | pyyaml | 1324717329 |
| 11 | pluggy | 1322867461 |
| 12 | cffi | 1273720277 |
| 13 | python-dateutil | 1225542934 |
| 14 | pycparser | 1209975803 |
| 15 | pygments | 1205463114 |
| 16 | pydantic | 1203961519 |
| 17 | pydantic-core | 1182786342 |
| 18 | numpy | 1152163457 |
| 19 | click | 1135332681 |
| 20 | setuptools | 1098034254 |
| 21 | anyio | 1093549692 |
| 22 | typing-inspection | 1051475552 |
| 23 | annotated-types | 1044575753 |
| 24 | pytest | 1007568887 |
| 25 | h11 | 1001503910 |
| 26 | iniconfig | 981149321 |
| 27 | botocore | 973554306 |
| 28 | six | 969905103 |
| 29 | attrs | 928806237 |
| 30 | markupsafe | 844835786 |
| 31 | httpx | 836336898 |
| 32 | httpcore | 823069265 |
| 33 | protobuf | 787934693 |
| 34 | python-dotenv | 768887110 |
| 35 | pyjwt | 752328611 |
| 36 | s3transfer | 747685283 |
| 37 | opentelemetry-api | 735312907 |
| 38 | tzdata | 733952532 |
| 39 | starlette | 721341273 |
| 40 | pandas | 714859920 |
| 41 | pillow | 714619152 |
| 42 | jinja2 | 702414073 |
| 43 | uvicorn | 698214538 |
| 44 | rpds-py | 689485580 |
| 45 | jsonschema | 678388946 |
| 46 | platformdirs | 670447798 |
| 47 | referencing | 649095064 |
| 48 | jsonschema-specifications | 645716738 |
| 49 | pathspec | 634532780 |
| 50 | filelock | 628533301 |

### Ranks 51–100 · tooling, caches, data and specialized runtimes

| Rank | PyPI project | 30-day downloads |
|---:|---|---:|---|
| 51 | jmespath | 623778879 |
| 52 | markdown-it-py | 613819926 |
| 53 | pip | 607360230 |
| 54 | tomlkit | 603687589 |
| 55 | rich | 588377806 |
| 56 | fsspec | 584531966 |
| 57 | mdurl | 578333381 |
| 58 | annotated-doc | 575954238 |
| 59 | multidict | 574869389 |
| 60 | aiobotocore | 564155414 |
| 61 | yarl | 562947119 |
| 62 | aiohttp | 560918969 |
| 63 | fastapi | 556012846 |
| 64 | websockets | 550779062 |
| 65 | propcache | 548635556 |
| 66 | python-multipart | 525885524 |
| 67 | frozenlist | 522254263 |
| 68 | sniffio | 519182005 |
| 69 | pydantic-settings | 514223013 |
| 70 | aiosignal | 510744863 |
| 71 | aiohappyeyeballs | 507843736 |
| 72 | googleapis-common-protos | 507816098 |
| 73 | tqdm | 502089808 |
| 74 | pyasn1 | 487017553 |
| 75 | pytz | 478481339 |
| 76 | httpx2 | 478149676 |
| 77 | truststore | 478129387 |
| 78 | httpcore2 | 477373346 |
| 79 | wrapt | 470999393 |
| 80 | ruff | 439391056 |
| 81 | google-auth | 438178965 |
| 82 | lxml | 437957203 |
| 83 | trove-classifiers | 437865540 |
| 84 | jiter | 437225292 |
| 85 | sqlalchemy | 429137760 |
| 86 | scipy | 427814466 |
| 87 | tenacity | 423650343 |
| 88 | hatchling | 415966957 |
| 89 | pyarrow | 415344057 |
| 90 | greenlet | 412634806 |
| 91 | regex | 409671632 |
| 92 | pyparsing | 406902657 |
| 93 | psutil | 404620242 |
| 94 | pyasn1-modules | 403218717 |
| 95 | zipp | 393877414 |
| 96 | openai | 388245457 |
| 97 | watchfiles | 387353775 |
| 98 | grpcio-status | 386097778 |
| 99 | importlib-metadata | 382466548 |
| 100 | grpcio | 379956884 |

Across the set, a nonempty `__pycache__` is recognized as a build output only when every entry is a regular CPython PEP 3147/488 bytecode file (or a pytest assertion rewrite tagged `-pytest-<version>`) and has a regular sibling `.py` source; orphan bytecode, symlinks, subdirectories, and stray files prevent recognition. mypy/ruff caches require a relevant project config plus the standard nonempty `CACHEDIR.TAG` signature. Build outputs, environments, coverage reports, and arbitrary package data are not inferred from package popularity; absent a robust project-local signature they remain preserved/review-only.
