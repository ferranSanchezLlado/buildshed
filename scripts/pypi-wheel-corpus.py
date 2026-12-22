#!/usr/bin/env python3
"""Reproduce the offline PyPI name/wheel-filename corpus inventory.

Downloads the official top-PyPI 30-day ranking and the PyPI JSON metadata for
the first N projects. This is an evidence/benchmark tool, never used at runtime
or in ordinary tests.
"""
import concurrent.futures
import json
import re
import ssl
import sys
import urllib.request

TOP = "https://hugovk.github.io/top-pypi-packages/top-pypi-packages-30-days.min.json"
WHEEL = re.compile(r"^[A-Za-z0-9_.]+-[A-Za-z0-9_.]+(?:-[A-Za-z0-9_.]+)?-[A-Za-z0-9_.]+-[A-Za-z0-9_.]+-[A-Za-z0-9_.]+\.whl$")
N = int(sys.argv[1]) if len(sys.argv) > 1 else 3000
try:
    import certifi
    TLS = ssl.create_default_context(cafile=certifi.where())
except ImportError:
    # pip vendors certifi in common Python installations.
    from pip._vendor import certifi
    TLS = ssl.create_default_context(cafile=certifi.where())

def get(url):
    request = urllib.request.Request(url, headers={"User-Agent": "buildshed-pypi-corpus/1.0"})
    with urllib.request.urlopen(request, timeout=30, context=TLS) as response:
        return response.read()

rows = json.loads(get(TOP))["rows"]
projects = rows[:N]

def inspect(row):
    data = json.loads(get(f"https://pypi.org/pypi/{row['project']}/json"))
    names = {f["filename"] for release in data.get("releases", {}).values()
             for f in release if f["filename"].endswith(".whl")}
    valid = sum(bool(WHEEL.fullmatch(name)) for name in names)
    return row["project"], len(names), valid

with concurrent.futures.ThreadPoolExecutor(max_workers=12) as pool:
    results = list(pool.map(inspect, projects))
print(json.dumps({
    "source": TOP,
    "pypi_json": "https://pypi.org/pypi/{project}/json",
    "ranked_projects_requested": N,
    "ranked_projects_present": len(projects),
    "projects_with_wheels": sum(count > 0 for _, count, _ in results),
    "distinct_real_wheel_filenames": sum(count for _, count, _ in results),
    "filenames_matching_basic_wheel_shape": sum(valid for _, _, valid in results),
}, indent=2))
