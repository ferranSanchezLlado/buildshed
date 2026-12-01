# Python ecosystem coverage

## Snapshot

Source: [Hugo van Kemenade's top-pypi-packages dataset](https://hugovk.github.io/top-pypi-packages/top-pypi-packages-30-days.min.json), fetched 2026-12-01 07:40:47 UTC (HTTP `Last-Modified`: 2026-12-01 06:59:17 UTC; ETag `6b0e7045-c04b6`).
The source reports `download_count` per project for the trailing 30 days (not unique users or installs). The ranking below matches the first 100 rows of that captured JSON; counts are snapshot values and will change.

## Top 100 and cleanup disposition

Grouped disposition identifies the likely project role, not a deletion rule. Individual packages, wheels, and installed environments are not recognized for deletion; only evidenced build/cache outputs should be.

### General dependencies, HTTP, serialization, and runtime support

| Rank | PyPI project | 30-day downloads | Disposition |
|---:|---|---:|---|
| 1 | boto3 | 2441414355 | Installed dependency; preserve |
| 2 | packaging | 1960895939 | Installed dependency; preserve |
| 3 | typing-extensions | 1796281977 | Installed dependency; preserve |
| 4 | certifi | 1718791262 | Installed dependency; preserve |
| 5 | idna | 1693170010 | Installed dependency; preserve |
| 6 | urllib3 | 1580136593 | Installed dependency; preserve |
| 7 | charset-normalizer | 1527784869 | Installed dependency; preserve |
| 8 | requests | 1475670244 | Installed dependency; preserve |
| 9 | cryptography | 1361212430 | Installed dependency; preserve |
| 10 | pyyaml | 1324717329 | Installed dependency; preserve |
| 11 | pluggy | 1322867461 | Test/plugin runtime dependency; preserve |
| 12 | cffi | 1273720277 | Installed dependency; preserve |
| 13 | python-dateutil | 1225542934 | Installed dependency; preserve |
| 14 | pycparser | 1209975803 | Installed dependency; preserve |
| 15 | pygments | 1205463114 | Installed dependency; preserve |
| 16 | pydantic | 1203961519 | Installed dependency; preserve |
| 17 | pydantic-core | 1182786342 | Installed dependency; preserve |
| 18 | numpy | 1152163457 | Installed dependency; preserve |
| 19 | click | 1135332681 | Installed dependency; preserve |
| 20 | setuptools | 1098034254 | Build/install dependency; preserve |
| 21 | anyio | 1093549692 | Installed dependency; preserve |
| 22 | typing-inspection | 1051475552 | Installed dependency; preserve |
| 23 | annotated-types | 1044575753 | Installed dependency; preserve |
| 24 | pytest | 1007568887 | Test dependency; preserve; `.pytest_cache` is recognized with markers |
| 25 | h11 | 1001503910 | Installed dependency; preserve |
| 26 | iniconfig | 981149321 | Test dependency; preserve |
| 27 | botocore | 973554306 | Installed dependency; preserve |
| 28 | six | 969905103 | Installed dependency; preserve |
| 29 | attrs | 928806237 | Installed dependency; preserve |
| 30 | markupsafe | 844835786 | Installed dependency; preserve |
| 31 | httpx | 836336898 | Installed dependency; preserve |
| 32 | httpcore | 823069265 | Installed dependency; preserve |
| 33 | protobuf | 787934693 | Installed dependency; preserve |
| 34 | python-dotenv | 768887110 | Installed dependency; preserve |
| 35 | pyjwt | 752328611 | Installed dependency; preserve |
| 36 | s3transfer | 747685283 | Installed dependency; preserve |
| 37 | opentelemetry-api | 735312907 | Installed dependency; preserve |
| 38 | tzdata | 733952532 | Installed dependency; preserve |
| 39 | starlette | 721341273 | Installed dependency; preserve |
| 40 | pandas | 714859920 | Installed dependency; preserve |
| 41 | pillow | 714619152 | Installed dependency; preserve |
| 42 | jinja2 | 702414073 | Installed dependency; preserve |
| 43 | uvicorn | 698214538 | Installed dependency; preserve |
| 44 | rpds-py | 689485580 | Installed dependency; preserve |
| 45 | jsonschema | 678388946 | Installed dependency; preserve |
| 46 | platformdirs | 670447798 | Installed dependency; preserve |
| 47 | referencing | 649095064 | Installed dependency; preserve |
| 48 | jsonschema-specifications | 645716738 | Installed dependency; preserve |
| 49 | pathspec | 634532780 | Installed dependency; preserve |
| 50 | filelock | 628533301 | Installed dependency; preserve |

### Tooling, caches, data/science, and specialized runtimes

| Rank | PyPI project | 30-day downloads | Disposition |
|---:|---|---:|---|
| 51 | jmespath | 623778879 | Installed dependency; preserve |
| 52 | markdown-it-py | 613819926 | Installed dependency; preserve |
| 53 | pip | 607360230 | Installer/environment content; preserve |
| 54 | tomlkit | 603687589 | Installed dependency; preserve |
| 55 | rich | 588377806 | Installed dependency; preserve |
| 56 | fsspec | 584531966 | Installed dependency; preserve |
| 57 | mdurl | 578333381 | Installed dependency; preserve |
| 58 | annotated-doc | 575954238 | Installed dependency; preserve |
| 59 | multidict | 574869389 | Installed dependency; preserve |
| 60 | aiobotocore | 564155414 | Installed dependency; preserve |
| 61 | yarl | 562947119 | Installed dependency; preserve |
| 62 | aiohttp | 560918969 | Installed dependency; preserve |
| 63 | fastapi | 556012846 | Installed dependency; preserve |
| 64 | websockets | 550779062 | Installed dependency; preserve |
| 65 | propcache | 548635556 | Installed dependency; preserve |
| 66 | python-multipart | 525885524 | Installed dependency; preserve |
| 67 | frozenlist | 522254263 | Installed dependency; preserve |
| 68 | sniffio | 519182005 | Installed dependency; preserve |
| 69 | pydantic-settings | 514223013 | Installed dependency; preserve |
| 70 | aiosignal | 510744863 | Installed dependency; preserve |
| 71 | aiohappyeyeballs | 507843736 | Installed dependency; preserve |
| 72 | googleapis-common-protos | 507816098 | Installed dependency; preserve |
| 73 | tqdm | 502089808 | Installed dependency; preserve |
| 74 | pyasn1 | 487017553 | Installed dependency; preserve |
| 75 | pytz | 478481339 | Installed dependency; preserve |
| 76 | httpx2 | 478149676 | Installed dependency; preserve |
| 77 | truststore | 478129387 | Installed dependency; preserve |
| 78 | httpcore2 | 477373346 | Installed dependency; preserve |
| 79 | wrapt | 470999393 | Installed dependency; preserve |
| 80 | ruff | 439391056 | Linter; preserve; `.ruff_cache` recognized with `CACHEDIR.TAG` |
| 81 | google-auth | 438178965 | Installed dependency; preserve |
| 82 | lxml | 437957203 | Installed dependency; preserve |
| 83 | trove-classifiers | 437865540 | Build/tooling dependency; preserve |
| 84 | jiter | 437225292 | Installed dependency; preserve |
| 85 | sqlalchemy | 429137760 | Installed dependency; preserve |
| 86 | scipy | 427814466 | Installed dependency; preserve |
| 87 | tenacity | 423650343 | Installed dependency; preserve |
| 88 | hatchling | 415966957 | Build backend; preserve |
| 89 | pyarrow | 415344057 | Installed dependency; preserve |
| 90 | greenlet | 412634806 | Installed dependency; preserve |
| 91 | regex | 409671632 | Installed dependency; preserve |
| 92 | pyparsing | 406902657 | Installed dependency; preserve |
| 93 | psutil | 404620242 | Installed dependency; preserve |
| 94 | pyasn1-modules | 403218717 | Installed dependency; preserve |
| 95 | zipp | 393877414 | Installed dependency; preserve |
| 96 | openai | 388245457 | Installed dependency; preserve |
| 97 | watchfiles | 387353775 | Installed dependency; preserve |
| 98 | grpcio-status | 386097778 | Installed dependency; preserve |
| 99 | importlib-metadata | 382466548 | Installed dependency; preserve |
| 100 | grpcio | 379956884 | Installed dependency; preserve |

Across the set, a nonempty `__pycache__` is recognized as a build output only when every entry is a regular CPython PEP 3147/488 bytecode file and has a regular sibling `.py` source; orphan bytecode, symlinks, subdirectories, and stray files prevent recognition. mypy/ruff caches require a relevant project config plus the standard nonempty `CACHEDIR.TAG` signature. Build outputs, environments, coverage reports, and arbitrary package data are not inferred from package popularity; absent a robust project-local signature they remain preserved/review-only.
