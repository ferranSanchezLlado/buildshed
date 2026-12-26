#!/usr/bin/env python3
"""Compare two buildshed executables, scenario by scenario.

Each round runs both executables once per scenario, one directly after the other, in
alternating order. The change is the mean of the paired log ratios without the outer fifth
at each end, with a 95% bootstrap interval; `*` marks one that excludes zero. Give the
same executable twice to see the noise floor. Both must print the same, and leave the
same files with the same sizes, or the run fails; --allow-difference only reports that.

  wall   elapsed time
  cpu    user and system time, with that of the Git processes it waited for
  instr  instructions of buildshed itself in user and kernel mode, hardly affected by
         other load (macOS only)
  peak   memory; Linux never shows less than Python itself uses

Fixtures come from a fixed seed. --corpus adds previews of real trees, one for each
directory in it (see make_corpus.sh). Scenarios that change files get a fresh copy at
the same path for every run, by cloning where the filesystem can.
"""

import argparse
import base64
import ctypes
import hashlib
import json
import math
import os
from pathlib import Path
import random
import re
import shutil
import subprocess
import sys
import tempfile
import time

SEED = 2027
MIB = 1 << 20
MACOS = sys.platform == "darwin"
METRICS = ("wall", "cpu", "instr", "peak")
WORDS = [f"{word}{i}" for i in range(40) for word in
         ("error", "request", "user", "GET /api/", "timeout=", "id:", "cache", "warn", "ok", "null")]


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data if isinstance(data, bytes) else data.encode())


def git(root, *args, data=None):
    env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
    # New versions of Git pack a repository after a commit, whatever `gc.auto` says.
    command = ["git", "-c", "user.name=b", "-c", "user.email=b@example.invalid", "-c", "maintenance.auto=false"]
    subprocess.run([*command, *args], cwd=root, env=env, input=data, check=True, stdout=subprocess.DEVNULL)


def repository(root, ignore):
    write(root / ".gitignore", ignore)
    git(root, "init", "-q", "-b", "main")
    git(root, "add", "-A")
    git(root, "commit", "-q", "-m", "Seed")


def text(rng, size):
    """Log lines, about as compressible as real ones."""
    lines, length = [], 0
    while length < size:
        line = f"2025-01-{rng.randint(1, 28):02} {rng.getrandbits(40):x} {' '.join(rng.choices(WORDS, k=9))}\n"
        lines.append(line)
        length += len(line)
    return "".join(lines).encode()[:size]


def sources(root, rng, directories, files):
    for d in range(directories):
        for f in range(files):
            write(root / f"src/m{d % 23}/n{d}/file{f}.c", b"int x;\n" * rng.randint(1, 200))


def node_modules(root, rng, packages):
    write(root / "package.json", '{"name":"demo","version":"1.0.0"}')
    write(root / "package-lock.json", '{"name":"demo","lockfileVersion":3}')
    write(root / "node_modules/.package-lock.json", '{"name":"demo","lockfileVersion":3,"packages":{}}')
    for p in range(packages):
        for f in range(rng.randint(5, 40)):
            write(root / f"node_modules/p{p}/lib{f % 4}/f{f}.js", b"x" * rng.randint(20, 3000))


def cargo(root, rng, units):
    write(root / "Cargo.toml", '[package]\nname = "demo"\nversion = "0.1.0"\n')
    write(root / "target/.rustc_info.json", "{}")
    write(root / "target/CACHEDIR.TAG", "Signature: 8a477f597d28d172789f06886806bc55")
    for u in range(units):
        for name in (f"deps/lib{u}.rmeta", f"deps/lib{u}.d", f".fingerprint/u{u}/dep", f".fingerprint/u{u}/json"):
            write(root / "target/debug" / name, b"x" * rng.randint(20, 3000))


def small_repositories(root, rng, count=100):
    for r in range(count):
        repo = root / f"repo{r}"
        sources(repo, rng, 3, 5)
        cargo(repo, rng, 6) if r % 2 else node_modules(repo, rng, 3)
        repository(repo, "/target/\n/node_modules/\n")


def many_outputs(root, rng):
    """Bytecode caches in one repository, a third of them ignored by the files' names only."""
    for d in range(400):
        package = root / f"pkg{d % 20}/sub{d}"
        write(package / "mod.py", "x = 1\n")
        for f in range(4):
            name = "legacy" if d % 3 == 0 else "__pycache__"
            write(package / "__pycache__" / f"mod.cpython-3{f + 9}.pyc", name * rng.randint(3, 90))
    repository(root, "*.pyc\n")


def huge_outputs(root, rng):
    node_modules(root / "web", rng, 400)
    cargo(root / "tool", rng, 3000)


def npm_cache(root, rng):
    """A cache inside a project, where each blob must be named in the lockfile."""
    packages = {}
    for p in range(500):
        blob = rng.randbytes(2000)
        digest = hashlib.sha512(blob)
        name = digest.hexdigest()
        write(root / ".npm/_cacache/content-v2/sha512" / name[:2] / name[2:4] / name[4:], blob)
        packages[f"node_modules/p{p}"] = {"resolved": f"https://registry.npmjs.org/p{p}/-/p{p}-1.0.0.tgz",
                                          "integrity": f"sha512-{base64.b64encode(digest.digest()).decode()}"}
    write(root / "package.json", '{"name":"demo","version":"1.0.0"}')
    write(root / "package-lock.json", json.dumps({"name": "demo", "lockfileVersion": 3, "packages": packages}))
    write(root / ".npmrc", "cache=.npm\n")


def worktrees(root, rng):
    owner = root / "owner"
    sources(owner, rng, 40, 20)
    repository(owner, "/target/\n")
    for w in range(6):
        git(owner, "worktree", "add", "-q", "-b", f"w{w}", f"../w{w}")
        if w % 3 == 0:
            write(root / f"w{w}/src/m0/n0/file0.c", "changed")


def text_files(count, low, high):
    def fixture(root, rng):
        repository(root, "*.log*\n")
        for i in range(count):
            write(root / f"logs/d{i % 9}/{i}.log", text(rng, rng.randint(low, high)))
    return fixture


def media(root, rng):
    for i in range(40):
        write(root / f"media/{i}.mp4", rng.randbytes(rng.randint(2 * MIB, 6 * MIB)))


def loose_objects(root, rng):
    for r in range(2):
        sources(root / f"repo{r}", rng, 30, 12)
        git(root / f"repo{r}", "init", "-q", "-b", "main")
        for f in range(800):
            write(root / f"repo{r}/src/m0/u{f}.c", str(rng.random()))
        git(root / f"repo{r}", "add", "-A")
        git(root / f"repo{r}", "commit", "-q", "-m", "Seed")


def source_tree(root, rng):
    sources(root, rng, 4000, 12)
    repository(root, "/target/\n")


SMALL_LOGS = text_files(600, 70_000, 400_000)
LARGE_LOGS = text_files(3, 50 * MIB, 70 * MIB)
ONE = lambda root, rng: small_repositories(root, rng, 1)
CLEAN = ("clean", "--yes", "--older-than", "0")
PACK = (*CLEAN, "--compress")
# name: (fixture, arguments before the root, whether it changes files, arguments that prepare it)
SCENARIOS = {
    "startup": (lambda root, rng: None, (), False, None),
    "scan-sources": (source_tree, ("--older-than", "0"), False, None),
    "scan-huge": (huge_outputs, ("--older-than", "0"), False, None),
    "scan-repositories": (small_repositories, ("--older-than", "0"), False, None),
    "scan-compress": (small_repositories, ("--older-than", "0", "--compress"), False, None),
    "scan-npm-cache": (npm_cache, ("--older-than", "0"), False, None),
    "scan-worktrees": (worktrees, ("--older-than", "0"), False, None),
    "scan-verbose": (many_outputs, ("--older-than", "0", "-v"), False, None),
    "scan-json": (many_outputs, ("--older-than", "0", "--json"), False, None),
    "clean-one": (ONE, CLEAN, True, None),
    "clean-many": (many_outputs, CLEAN, True, None),
    "clean-huge": (huge_outputs, CLEAN, True, None),
    "clean-repositories": (small_repositories, CLEAN, True, None),
    "clean-worktrees": (worktrees, CLEAN, True, None),
    "compress-small": (SMALL_LOGS, (*PACK, "--large", "64KiB"), True, None),
    "compress-large": (LARGE_LOGS, PACK, True, None),
    "compress-media": (media, PACK, True, None),
    "pack-objects": (loose_objects, PACK, True, None),
    "restore-small": (SMALL_LOGS, ("restore", "--yes"), True, (*PACK, "--large", "64KiB")),
    "restore-large": (LARGE_LOGS, ("restore", "--yes"), True, PACK),
    "restore-check": (LARGE_LOGS, ("restore", "--check"), False, PACK),
}


class Workspace:
    def __init__(self, directory):
        self.directory = directory
        # Everything runs here, because linked worktrees hold absolute paths.
        self.live = directory / "live"
        home = directory / "home"
        home.mkdir(parents=True, exist_ok=True)
        self.env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
        self.env.update(HOME=str(home), XDG_CONFIG_HOME=str(home), LC_ALL="C")

    def execute(self, command):
        """Run `command` and return its metrics and output."""
        with tempfile.TemporaryFile(dir=self.directory) as out:
            start = time.perf_counter()
            child = os.posix_spawn(command[0], command, self.env, file_actions=[
                (os.POSIX_SPAWN_OPEN, 0, os.devnull, os.O_RDONLY, 0),
                (os.POSIX_SPAWN_DUP2, out.fileno(), 1), (os.POSIX_SPAWN_DUP2, out.fileno(), 2)])
            os.waitid(os.P_PID, child, os.WEXITED | os.WNOWAIT)
            wall = time.perf_counter() - start
            # The counters of `rusage_info_v4` outlive the process until it is waited for.
            counters = (ctypes.c_uint64 * 64)()
            if MACOS:
                ctypes.CDLL(None).proc_pid_rusage(child, 4, counters)
            _, status, usage = os.wait4(child, 0)
            out.seek(0)
            output = out.read().decode(errors="replace")
        if status:
            raise RuntimeError(f"{' '.join(command)} failed:\n{output[-2000:]}")
        peak = counters[30] if MACOS else usage.ru_maxrss << 10
        return dict(zip(METRICS, (wall, usage.ru_utime + usage.ru_stime, counters[31], peak))), output

    def copy(self, source, target):
        flags = ["-cRp"] if MACOS else ["-a", "--reflink=auto"]
        subprocess.run(["cp", *flags, str(source), str(target)], check=True)

    def template(self, name, binary):
        """The fixture of a scenario, made once and then only copied."""
        fixture, _, _, prepare = SCENARIOS[name]
        same = [other for other, (made, _, _, by) in SCENARIOS.items() if made is fixture and by == prepare]
        template = self.directory / f"template-{same[0]}"
        if not template.exists():
            shutil.rmtree(self.live, ignore_errors=True)
            self.live.mkdir()
            fixture(self.live, random.Random(SEED))
            if prepare:
                self.execute([binary, *prepare, str(self.live)])
            self.live.rename(template)
        return template

    def files(self):
        """Every path below the live tree with its size, but not the log, which holds no fixed order."""
        found = {}
        for directory, names, files in os.walk(self.live):
            names[:] = [name for name in names if name != ".buildshed"]
            for name in names + files:
                path = os.path.join(directory, name)
                info = os.lstat(path)
                # Git writes the time into indexes, and its threads make every pack a little different.
                size = -1 if name in names or "/.git/" in path else info.st_size
                found[re.sub(r"/pack-[0-9a-f]+", "/pack", path)] = size
        return found


def change(pairs, metric, rng):
    """The mean paired change of `metric` and its 95% interval, in percent."""
    logs = [math.log(b[metric] / a[metric]) for a, b in pairs if a[metric] and b[metric]]
    if not logs:
        return None

    def middle(values):
        values, cut = sorted(values), len(values) // 5
        kept = values[cut:len(values) - cut]
        return sum(kept) / len(kept)

    means = sorted(middle(rng.choices(logs, k=len(logs))) for _ in range(4000))
    return [100 * math.expm1(value) for value in (middle(logs), means[100], means[-101])]


def show(name, pairs, rng):
    row = f"{name:<20}"
    for metric in METRICS:
        found = change(pairs, metric, rng)
        if found is None:
            continue
        middle = sorted(a[metric] for a, _ in pairs)[len(pairs) // 2]
        base = {"wall": f"{middle * 1000:7.1f}ms", "cpu": f"{middle * 1000:7.1f}ms",
                "instr": f"{middle / 1e6:7.0f}M", "peak": f"{middle / MIB:6.1f}MiB"}[metric]
        mark = "*" if found[1] > 0 or found[2] < 0 else " "
        row += f"  {metric} {base} {found[0]:+6.1f}%{mark}[{found[1]:+.1f},{found[2]:+.1f}]"
    print(row, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    parser.add_argument("--rounds", type=int, default=10)
    parser.add_argument("--corpus", type=Path, help="directory of real trees to preview")
    parser.add_argument("--work", type=Path, help="keep the fixtures here for the next run")
    parser.add_argument("--allow-difference", action="store_true")
    parser.add_argument("scenarios", nargs="*", help=f"by default all of: {', '.join(SCENARIOS)}")
    args = parser.parse_args()
    binaries = [str(path.resolve(strict=True)) for path in (args.baseline, args.candidate)]
    real = {f"corpus/{path.name}": path for path in sorted((args.corpus or Path()).resolve().iterdir())
            if path.is_dir()} if args.corpus else {}
    chosen = args.scenarios or [*SCENARIOS, *real]
    if unknown := set(chosen) - {*SCENARIOS, *real}:
        parser.error(f"unknown scenario: {', '.join(unknown)}")

    with tempfile.TemporaryDirectory(prefix="buildshed-bench-") as temporary:
        space = Workspace((args.work or Path(temporary)).resolve())
        rng, results, differing = random.Random(SEED), {name: [] for name in chosen}, set()
        for number in range(args.rounds):
            for name in rng.sample(chosen, len(chosen)):
                changes, runs = False, [None, None]
                if name in real:
                    root, arguments = real[name], ("--older-than", "0")
                else:
                    _, arguments, changes, _ = SCENARIOS[name]
                    root = template = space.template(name, binaries[0])
                # Both orders equally often, so that what the first run warms up cancels out.
                for side in ((0, 1) if (number + sum(name.encode())) % 2 else (1, 0)):
                    if name in SCENARIOS:
                        root = space.live
                        shutil.rmtree(root, ignore_errors=True)
                        space.copy(template, root) if changes else template.rename(root)
                    metrics, output = space.execute([binaries[side], *arguments, str(root)])
                    runs[side] = metrics, output, space.files() if changes else None
                    if name in SCENARIOS and not changes:
                        root.rename(template)
                if runs[0][1:] != runs[1][1:]:
                    if not args.allow_difference:
                        for side, run in enumerate(runs):
                            (space.directory / f"output-{side}").write_text(run[1])
                        sys.exit(f"{name}: output or files differ")
                    differing.add(name)
                results[name].append((runs[0][0], runs[1][0]))
        shutil.rmtree(space.live, ignore_errors=True)
        for name, pairs in results.items():
            show(name + ("!" if name in differing else ""), pairs, rng)


if __name__ == "__main__":
    try:
        main()
    except (OSError, RuntimeError, subprocess.CalledProcessError) as error:
        sys.exit(f"bench: {error}")
