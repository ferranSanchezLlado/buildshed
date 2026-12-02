#!/usr/bin/env python3
"""Exercise purgo on real npm tarballs in an isolated, temporary project."""
import base64
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def main():
    binary = Path(sys.argv[1]).resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="purgo-npm-corpus-") as directory:
        project = Path(directory) / "project"
        project.mkdir()
        manifest = project / "package.json"
        manifest.write_text(json.dumps({
            "name": "purgo-corpus", "private": True,
            "dependencies": {"react-scripts": "5.0.1"},
        }))
        (project / ".npmrc").write_text("cache=./cache\nregistry=https://registry.npmjs.org/\n")
        env = {k: v for k, v in os.environ.items() if k.lower() != "npm_config_cache"}
        subprocess.run(["npm", "install", "--ignore-scripts", "--no-audit", "--no-fund"],
                       cwd=project, env=env, check=True, stdout=subprocess.DEVNULL)
        # Isolate tarball cleanup from the separate installed-dependency rule.
        install = Path(directory) / "install"
        (project / "node_modules").rename(install)
        lock = project / "package-lock.json"
        original_lock = lock.read_bytes()
        original_manifest = manifest.read_bytes()
        cache = project / "cache/_cacache"
        index = cache / "index-v5"
        index_before = {p: p.read_bytes() for p in index.rglob("*") if p.is_file()}
        assert index_before
        blobs = {}
        for key, entry in json.loads(original_lock)["packages"].items():
            integrity = entry.get("integrity", "")
            if not integrity.startswith("sha512-"):
                continue
            digest = base64.b64decode(integrity[7:], validate=True).hex()
            blob = cache / "content-v2/sha512" / digest[:2] / digest[2:4] / digest[4:]
            if blob.is_file():
                blobs[blob] = entry.get("name") or key.rsplit("node_modules/", 1)[-1]
        subprocess.run([binary, "clean", project], env=env, check=True, stdout=subprocess.DEVNULL)
        removed = {path: name for path, name in blobs.items() if not path.exists()}
        assert manifest.read_bytes() == original_manifest and lock.read_bytes() == original_lock
        assert index_before == {p: p.read_bytes() for p in index.rglob("*") if p.is_file()}
        packages = set(removed.values())
        print(json.dumps({"packages_with_cached_tarballs": len(set(blobs.values())),
                          "packages_with_removed_tarballs": len(packages),
                          "cached_tarballs": len(blobs), "removed_tarballs": len(removed),
                          "unchanged_index_files": len(index_before)}, indent=2))
        if len(packages) < 1000:
            raise SystemExit("Fewer than 1,000 distinct packages exercised")


if __name__ == "__main__":
    main()
