#!/usr/bin/env python3
"""Exercise buildshed on real npm tarballs in an isolated, temporary project."""
import argparse
import base64
from collections import Counter, defaultdict
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile
from urllib.parse import unquote


REGISTRY = "https://registry.npmjs.org/"
RESOLUTION_CUTOFF = "2026-12-01T00:00:00Z"


def cached_tarballs(project, cache):
    """Map unique on-disk blob paths to public registry package names."""
    blobs = defaultdict(set)
    lock = json.loads((project / "package-lock.json").read_bytes())
    for location, entry in lock["packages"].items():
        if "node_modules/" not in location:
            continue
        url = entry.get("resolved", "")
        if not url.startswith(REGISTRY):
            continue
        name, separator, tarball = url[len(REGISTRY):].partition("/-/")
        if not name or not separator or not tarball.endswith(".tgz"):
            continue
        for token in entry.get("integrity", "").split():
            if not token.startswith("sha512-"):
                continue
            digest = base64.b64decode(token[7:], validate=True).hex()
            if len(digest) != 128:
                continue
            blob = cache / "content-v2/sha512" / digest[:2] / digest[2:4] / digest[4:]
            if (project / blob).is_file():
                blobs[blob].add(unquote(name))
    return blobs


def protected_files(project, cache):
    paths = [project / name for name in (".npmrc", "package.json", "package-lock.json")]
    paths.extend(path for path in (project / cache / "index-v5").rglob("*") if path.is_file())
    return {path.relative_to(project): path.read_bytes() for path in paths}


def clean(binary, project, cache, blobs, protected, env):
    subprocess.run([binary, "clean", "--yes", "--older-than", "0", project], env=env, check=True, stdout=subprocess.DEVNULL)
    if protected_files(project, cache) != protected:
        raise SystemExit(f"{binary} changed a protected project or cache index file")
    return {blob: names for blob, names in blobs.items() if not (project / blob).exists()}


def per_package(blobs):
    return Counter(name for names in blobs.values() for name in names)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="buildshed binary to measure")
    parser.add_argument("--baseline", type=Path, help="pre-change binary to run on a copy")
    parser.add_argument("--snapshot", type=Path, help="write per-package tarball counts as TSV")
    args = parser.parse_args()
    binaries = {"candidate": args.binary.resolve(strict=True)}
    if args.baseline:
        binaries["baseline"] = args.baseline.resolve(strict=True)

    with tempfile.TemporaryDirectory(prefix="buildshed-npm-corpus-") as directory:
        root = Path(directory).resolve()
        project = root / "project"
        project.mkdir()
        (project / "package.json").write_text(json.dumps({
            "name": "buildshed-corpus", "private": True,
            "dependencies": {"react-scripts": "5.0.1"},
        }), encoding="utf-8")
        (project / ".npmrc").write_text(f"cache=./cache\nregistry={REGISTRY}\n", encoding="utf-8")
        env = {key: value for key, value in os.environ.items()
               if not key.lower().startswith("npm_config_")}
        env.update(npm_config_userconfig=str(root / "user.npmrc"),
                   npm_config_globalconfig=str(root / "global.npmrc"),
                   npm_config_update_notifier="false")
        subprocess.run(
            ["npm", "install", "--ignore-scripts", "--no-audit", "--no-fund",
             f"--before={RESOLUTION_CUTOFF}"],
            cwd=project, env=env, check=True, stdout=subprocess.DEVNULL,
        )
        # Isolate tarball cleanup from the separate installed-dependency rule.
        (project / "node_modules").rename(root / "install")
        cache = Path("cache/_cacache")
        protected = protected_files(project, cache)
        index_files = len(protected) - 3
        if index_files == 0:
            raise SystemExit("npm produced no cache index files")
        blobs = cached_tarballs(project, cache)
        available = per_package(blobs)
        projects = {"candidate": project}
        if args.baseline:
            projects["baseline"] = root / "baseline"
            shutil.copytree(project, projects["baseline"])
        removed = {}
        summary = {
            "npm": subprocess.check_output(["npm", "--version"], env=env, text=True).strip(),
            "node": subprocess.check_output(["node", "--version"], text=True).strip(),
            "platform": f"{platform.system()} {platform.machine()}",
            "resolution_cutoff": RESOLUTION_CUTOFF,
            "packages_with_cached_tarballs": len(available),
            "cached_tarballs": len(blobs),
            "unchanged_index_files_per_run": index_files,
        }
        for label, binary in binaries.items():
            missing = clean(binary, projects[label], cache, blobs, protected, env)
            removed[label] = per_package(missing)
            summary[label] = {
                "packages_with_removed_tarballs": len(removed[label]),
                "removed_tarballs": len(missing),
            }
        print(json.dumps(summary, indent=2))
        if len(removed["candidate"]) < 1000:
            raise SystemExit("Fewer than 1,000 distinct packages had a tarball removed")
        if args.snapshot:
            with args.snapshot.open("w", encoding="utf-8", newline="\n") as output:
                columns = ["package", "cached_tarballs", "candidate_removed"]
                if args.baseline:
                    columns.append("baseline_removed")
                output.write("\t".join(columns) + "\n")
                for name in sorted(available):
                    counts = [available[name], *(result[name] for result in removed.values())]
                    output.write("\t".join([name, *map(str, counts)]) + "\n")


if __name__ == "__main__":
    main()
