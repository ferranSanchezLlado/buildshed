#!/usr/bin/env python3
"""Paired, warm-filesystem benchmark for two buildshed executables.

Run --describe to inspect the seeded projects and planned outcomes. For tuning,
use --seed 17 --seed 41 and reserve 2027 for a separate holdout run. Paired
execution order is reproducibly randomized and balanced AB/BA per seed; when
round counts are odd, surplus orders are balanced globally where possible.
Reported min/max paired ratios are observed ranges, not confidence intervals.
"""

import argparse
from dataclasses import dataclass
import difflib
import hashlib
import json
import os
from pathlib import Path
import random
import stat
from statistics import median
import subprocess
import sys
import tempfile
from time import perf_counter


HOLDOUT = 2027
DEFAULT_SEEDS = (17, 41, HOLDOUT)
MIB = 1024 * 1024
TIMEOUT = 60
WORKTREE_OWNER = Path("05-worktree-owner")
CLEAN_CHECKOUT = Path("05-checkouts/clean")
DIRTY_CHECKOUT = Path("05-checkouts/dirty")


@dataclass(frozen=True)
class Ecosystem:
    name: str
    manifests: dict
    output: str
    evidence: str
    source: str
    artifact: str
    groups: tuple


ECOSYSTEMS = (
    Ecosystem("rust", {"Cargo.toml": '[package]\nname = "demo"\nversion = "0.1.0"\n'},
              "target", ".rustc_info.json", ".rs", ".rmeta",
              ("debug/deps", "debug/incremental", "release/deps")),
    Ecosystem("npm", {"package.json": '{"name":"demo","version":"1.0.0"}\n',
                      "package-lock.json": '{"name":"demo","lockfileVersion":3}\n'},
              "node_modules", ".package-lock.json", ".ts", ".js",
              ("@vendor", "@types", ".cache")),
    Ecosystem("python", {"pyproject.toml": '[project]\nname = "demo"\nversion = "0.1.0"\n',
                         "requirements.txt": "requests==2.32.5\n"},
              ".venv", "pyvenv.cfg", ".py", ".pyc",
              ("lib/python3.12/site-packages", "share", "bin")),
    Ecosystem("maven", {"pom.xml": "<project><modelVersion>4.0.0</modelVersion></project>\n"},
              "target", "maven-status/", ".java", ".class",
              ("classes", "test-classes", "generated-sources")),
    Ecosystem("cmake", {"CMakeLists.txt": "cmake_minimum_required(VERSION 3.20)\nproject(demo)\n"},
              "build", "CMakeCache.txt", ".cpp", ".o",
              ("CMakeFiles", "lib", "obj")),
    Ecosystem("dotnet", {"App.csproj": '<Project Sdk="Microsoft.NET.Sdk" />\n'},
              "obj", "project.assets.json", ".cs", ".dll",
              ("Debug/net8.0", "Release/net8.0", "ref")),
    Ecosystem("go", {"go.mod": "module example.com/demo\n\ngo 1.23\n"},
              "vendor", "modules.txt", ".go", ".go",
              ("golang.org/x", "github.com", "google.golang.org")),
)


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


def generate_project(root, project, eco, rng, profile):
    for name, contents in eco.manifests.items():
        write(root / project / name, contents.encode())

    for index in range(rng.randint(12, 24)):
        component = rng.choice(("api", "core", "types", "adapters", "commands"))
        name = f"module_{index:03d}{eco.source}"
        write(root / project / "src" / component / name,
              f"// {name}: build fixture {rng.getrandbits(48):012x}\n".encode())
    write(root / project / "docs" / "usage.md", b"# Usage\n\nSee the source examples.\n")
    write(root / project / "dist" / "fixture.txt", b"Generic directory; keep this fixture.\n")

    output = root / project / eco.output
    evidence = output / eco.evidence
    if eco.evidence.endswith("/"):
        evidence.mkdir(parents=True)
    else:
        write(evidence, b"build metadata\n")

    if profile == "wide":
        width, files_per_branch, depth = rng.randint(525, 620), 2, (0, 2)
    elif profile == "deep":
        width, files_per_branch, depth = rng.randint(4, 8), 14, (7, 12)
    else:
        width, files_per_branch, depth = rng.randint(4, 12), rng.randint(3, 8), (0, 4)

    for index in range(width):
        group = Path() if profile == "wide" else Path(rng.choice(eco.groups))
        branch = output / group / f"component-{index:04d}"
        # Mix shallow siblings with irregular nested paths in the same output.
        for level in range(rng.randint(*depth)):
            branch /= f"part-{level}-{rng.randrange(16):x}"
        branch.mkdir(parents=True)
        for number in range(files_per_branch):
            name = f"generated-{number:03d}{eco.artifact}"
            data = rng.getrandbits(64).to_bytes(8, "little") * rng.randint(3, 92)
            (branch / name).write_bytes(data)
    return project / eco.output


def git(root, env, *args):
    result = subprocess.run(
        ["git", "-c", f"core.hooksPath={os.devnull}",
         "-c", "user.name=Benchmark", "-c", "user.email=bench@example.invalid", *args],
        cwd=root, env=env, capture_output=True, timeout=TIMEOUT,
    )
    if result.returncode:
        raise RuntimeError(f"git {' '.join(args)} in {root}: {result.stderr.decode(errors='replace')}")


def init_repo(root, env, ignored, tracked_outputs):
    write(root / ".gitignore", "".join(f"/{path.as_posix()}/\n" for path in sorted(ignored)).encode())
    git(root, env, "init", "--quiet", "--template=", "-b", "main")
    git(root, env, "add", "--all", "--", ".")
    if tracked_outputs:
        git(root, env, "add", "--force", "--", *tracked_outputs)
    git(root, env, "commit", "--quiet", "--no-gpg-sign", "-m", "Seed benchmark project")


def generate(root, seed, env, worktrees):
    """Create an independent fixture and return labeled expected outputs."""
    rng = random.Random(seed)
    outcomes = {}
    git_env = dict(env, GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
                   GIT_AUTHOR_DATE="2025-01-01T00:00:00Z",
                   GIT_COMMITTER_DATE="2025-01-01T00:00:00Z")

    repo = Path("01-monorepo")
    ignored = []
    tracked = []
    ecosystems = list(ECOSYSTEMS) * rng.randint(2, 3)
    rng.shuffle(ecosystems)
    for index, eco in enumerate(ecosystems):
        section = rng.choice(("apps", "packages", "services", "tools/platform"))
        project = Path(section) / f"{index:02d}-{eco.name}"
        output = generate_project(root / repo, project, eco, rng, "mixed")
        # Always include both a forced index entry under an ignored output
        # and a recognized output with no ignore rule.
        if index % 8 == 0:
            ignored.append(output)
            marker = output / "checked-in-fixture.txt"
            write(root / repo / marker, b"Committed fixture inside ignored output.\n")
            tracked.append(marker)
            outcomes[repo / output] = "tracked despite ignore"
        elif index % 8 == 1:
            # Keep the output untracked as well as unignored. Move it out of the
            # way for the initial commit, then put it back unchanged.
            outcomes[repo / output] = "unignored and untracked"
        else:
            ignored.append(output)
            outcomes[repo / output] = "ignored"

    with tempfile.TemporaryDirectory(prefix="unignored-", dir=root.parent) as holding:
        pending = [path for path, role in outcomes.items() if role == "unignored and untracked"]
        for index, path in enumerate(pending):
            (root / path).rename(Path(holding) / str(index))
        init_repo(root / repo, git_env, ignored, tracked)
        for index, path in enumerate(pending):
            (Path(holding) / str(index)).rename(root / path)

    for profile, eco in (("wide", ECOSYSTEMS[1]), ("deep", ECOSYSTEMS[0])):
        repo = Path(f"02-{profile}-{eco.name}")
        output = generate_project(root / repo, Path("."), eco, rng, profile)
        init_repo(root / repo, git_env, [output], [])
        outcomes[repo / output] = f"ignored, {profile}"

    offline = list(ECOSYSTEMS)
    rng.shuffle(offline)
    for index, eco in enumerate(offline):
        project = Path("03-unversioned") / f"{index:02d}-{eco.name}"
        output = generate_project(root, project, eco, rng, "mixed")
        outcomes[output] = "unversioned"

    protected = generate_project(root, Path("03-unversioned/cross-build"),
                                 ECOSYSTEMS[4], rng, "mixed")
    nested = protected / "scratch" / "checked-out-tool"
    write(root / nested / "Cargo.toml", b"[package]\nname = 'nested-tool'\nversion = '0.1.0'\n")
    write(root / nested / "target/.rustc_info.json", b"{}\n")
    outcomes[protected] = "protected nested project"

    # Real checkouts can mix toolchains: one large Cargo output, a small nested
    # JS tool, and bytecode caches alongside otherwise ordinary Python sources.
    hybrid = Path("05-hybrid")
    cargo = generate_project(root, hybrid, ECOSYSTEMS[0], rng, "mixed")
    binary = root / cargo / "debug" / "fixture-tool"
    binary.parent.mkdir(parents=True, exist_ok=True)
    with binary.open("wb") as stream:
        stream.truncate(rng.randint(24, 48) * MIB)
    js = generate_project(root, hybrid / "tools/web", ECOSYSTEMS[1], rng, "mixed")
    bytecode = hybrid / "scripts/__pycache__"
    write(root / hybrid / "scripts/helper.py", b"def helper(): pass\n")
    write(root / bytecode / "helper.cpython-312.pyc", b"fixture bytecode\n")
    desktop = hybrid / ".DS_Store"
    write(root / desktop, b"fixture metadata\n")
    outputs = [cargo, js, bytecode]
    init_repo(root / hybrid, git_env, [path.relative_to(hybrid) for path in outputs], [])
    outcomes.update((path, "ignored, mixed toolchains") for path in outputs)

    reviews = [desktop]
    for name in ("04-reference/capture.bin", "04-reference/media/sample.mov",
                 "03-unversioned/assets/evaluation.parquet"):
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("wb") as stream:
            stream.write(b"Reference data\n")
            stream.seek(50 * MIB + rng.randrange(12 * MIB))
            stream.write(b"\n")
        reviews.append(Path(name))

    if worktrees:
        owner = root / WORKTREE_OWNER
        write(owner / "src/tool.py", f"SEED = {seed}\n".encode())
        init_repo(owner, git_env, [], [])
        (root / CLEAN_CHECKOUT.parent).mkdir()
        for checkout in (CLEAN_CHECKOUT, DIRTY_CHECKOUT):
            git(owner, git_env, "worktree", "add", "--quiet", "-b", checkout.name,
                str(root / checkout))
        write(root / DIRTY_CHECKOUT / "src/tool.py", b"# Uncommitted change\n")
        outcomes[CLEAN_CHECKOUT] = "remove clean checkout"
        outcomes[DIRTY_CHECKOUT] = "retain dirty checkout"
    return outcomes, reviews


def snapshot(root):
    """Record paths, entry types, permissions, and file contents, without following links."""
    entries = {}
    pending = [Path()]
    while pending:
        directory = pending.pop()
        with os.scandir(root / directory) as children:
            for entry in children:
                if entry.name == ".buildshed":
                    continue  # The log of a clean, absent from older versions.
                relative = directory / entry.name
                mode = entry.stat(follow_symlinks=False).st_mode
                content = None
                if stat.S_ISDIR(mode):
                    pending.append(relative)
                elif stat.S_ISLNK(mode):
                    content = os.readlink(entry.path)
                elif stat.S_ISREG(mode):
                    digest = hashlib.sha256()
                    with open(entry.path, "rb") as stream:
                        backlink = entry.name == "gitdir" and relative.parts[-4:-2] == (".git", "worktrees")
                        if entry.name == ".git" or backlink:
                            # Linked checkout pointers contain this copy's absolute root.
                            pointer = stream.read()
                            # Git for Windows can write forward slashes even
                            # when Python represents the same root with backslashes.
                            for prefix in (root.as_posix() + "/", str(root) + os.sep):
                                pointer = pointer.replace(os.fsencode(prefix), b"<root>/")
                            digest.update(pointer)
                        else:
                            for block in iter(lambda: stream.read(MIB), b""):
                                digest.update(block)
                    content = digest.hexdigest()
                entries[relative] = (mode, content)
    return entries


def compare_trees(expected, actual, label):
    if expected != actual:
        changed = sorted(path for path in expected.keys() | actual.keys()
                         if expected.get(path) != actual.get(path))
        sample = ", ".join(str(path) for path in changed[:8])
        raise RuntimeError(f"{label}: {len(changed)} tree entries differ: {sample}")


def comparable_tree(tree):
    # Git's index stores per-checkout filesystem stat data. Each copy's full
    # index is still checked for mutations against its own initial snapshot.
    return {path: value for path, value in tree.items()
            if path.parts[-2:] != (".git", "index")
            and not (path.name == "index" and path.parts[-4:-2] == (".git", "worktrees"))}


def run(binary, command, root, env, worktrees):
    # Fixtures are freshly created, so disable the staleness cutoff for outputs
    # and worktrees alike. The scan lists protected paths for check_scan.
    args = [binary, "-v"] if command == "scan" else [binary, "clean", "--yes"]
    args += [".", "--older-than", "0"]
    start = perf_counter()
    result = subprocess.run(args, cwd=root, env=env, capture_output=True, timeout=TIMEOUT)
    elapsed = perf_counter() - start
    if result.returncode:
        raise RuntimeError(
            f"{binary} {command} exited {result.returncode}:\n"
            f"{result.stderr.decode(errors='replace')}\n{result.stdout.decode(errors='replace')}"
        )
    return elapsed, result.stdout


def compare_stdout(baseline, candidate, label):
    if baseline != candidate:
        diff = difflib.unified_diff(
            baseline.decode(errors="backslashreplace").splitlines(keepends=True),
            candidate.decode(errors="backslashreplace").splitlines(keepends=True),
            fromfile="baseline", tofile="candidate",
        )
        raise RuntimeError(f"{label}: stdout differs\n{''.join(diff)}")


def check_scan(stdout, outcomes, reviews, label):
    expected = []
    for path, role in outcomes.items():
        if role.startswith(("ignored", "unversioned")):
            expected.append((b"CANDIDATE", json.dumps(str(path)).encode()))
        elif role == "remove clean checkout":
            expected.append((b"WORKTREE", json.dumps(str(path)).encode()))
        elif role != "retain dirty checkout":  # That one is scanned, but has no outputs.
            expected.append((b"PROTECTED", json.dumps(str(path)).encode()))
    expected.extend((b"REVIEW", json.dumps(str(path)).encode()) for path in reviews)

    actual = []
    for line in stdout.splitlines():
        kind = line.split(maxsplit=1)[0] if line else b""
        if kind in (b"CANDIDATE", b"WORKTREE", b"PROTECTED", b"REVIEW"):
            _, opening, tail = line.partition(b'"')
            name, closing, _ = tail.partition(b'"')
            actual.append((kind, opening + name + closing))
    if sorted(expected) != sorted(actual):
        diff = difflib.unified_diff(
            [f"{kind.decode()} {path.decode()}\n" for kind, path in sorted(expected)],
            [f"{kind.decode()} {path.decode(errors='replace')}\n" for kind, path in sorted(actual)],
            fromfile="expected", tofile="actual",
        )
        raise RuntimeError(f"{label} scan: unexpected entries\n{''.join(diff)}")


def deletion_report(stdout):
    # Clean prints the preview before reporting completed deletions.
    lines = stdout.splitlines(keepends=True)
    for index, line in enumerate(lines):
        if line.startswith((b"DELETED ", b"Deleted ", b"Nothing to clean.")):
            return b"".join(lines[index:])
    raise RuntimeError("clean did not report completed deletions")


def benchmark_pair(binaries, seed, round_number, order, env, temp, worktrees):
    label = f"seed {seed}, round {round_number}"
    with tempfile.TemporaryDirectory(prefix="pair-", dir=temp) as pair:
        # A linked checkout's reported size includes its absolute Git pointer.
        roots = {"baseline": Path(pair) / "base", "candidate": Path(pair) / "test"}
        before = {}
        for side in order:
            outcomes, reviews = generate(roots[side], seed, env, worktrees)
            before[side] = snapshot(roots[side])
        baseline_tree, candidate_tree = (comparable_tree(before[side]) for side in ("baseline", "candidate"))
        compare_trees(baseline_tree, candidate_tree, f"{label} fixture setup")

        removed = {path for path, role in outcomes.items()
                   if role.startswith(("ignored", "unversioned", "remove clean checkout"))}
        if worktrees:
            removed.add(WORKTREE_OWNER / ".git/worktrees" / CLEAN_CHECKOUT.name)
        timings = {}
        for command in ("scan", "clean"):
            results = {side: run(binaries[side], command, roots[side], env, worktrees) for side in order}
            baseline_time, baseline_stdout = results["baseline"]
            candidate_time, candidate_stdout = results["candidate"]
            timings[command] = baseline_time, candidate_time
            if command == "scan":
                compare_stdout(baseline_stdout, candidate_stdout, f"{label} scan")
                check_scan(baseline_stdout, outcomes, reviews, label)
            else:
                compare_stdout(deletion_report(baseline_stdout), deletion_report(candidate_stdout),
                               f"{label} clean")

            for side in order:
                expected = before[side]
                if command == "clean":
                    expected = {path: value for path, value in expected.items()
                                if path not in removed and removed.isdisjoint(path.parents)}
                compare_trees(expected, snapshot(roots[side]), f"{label} {side} {command}")
        return timings


def describe(root, seed, env, worktrees):
    outcomes, reviews = generate(root, seed, env, worktrees)
    files = sum(len(names) for _, _, names in os.walk(root))
    print(f"Seed {seed}: {len(outcomes)} recognized outputs, {files} files including Git metadata")
    for path, expectation in sorted(outcomes.items()):
        print(f"  {expectation:<24} {path}")
    for path in reviews:
        print(f"  {'review only':<24} {path} ({(root / path).stat().st_size / MIB:.1f} MiB)")


def print_timings(label, samples):
    for command in ("scan", "clean"):
        timings = [sample[command] for sample in samples]
        baseline = median(a for a, _ in timings)
        candidate = median(b for _, b in timings)
        ratios = [b / a for a, b in timings]
        ratio = median(ratios)
        print(f"{label:<19} {command:<5} {baseline * 1000:8.1f} ms  "
              f"{candidate * 1000:8.1f} ms  {ratio:6.3f}x  "
              f"observed {min(ratios):.3f}–{max(ratios):.3f}x", flush=True)


def execution_orders(seeds, rounds):
    """Return deterministic randomized orders, balanced per seed and globally."""
    rng = random.Random(f"{seeds}:{rounds}")
    ab = ("baseline", "candidate")
    ba = ("candidate", "baseline")
    extra = rng.choice([ab, ba])
    for _ in seeds:
        orders = [ab, ba] * (rounds // 2)
        if rounds % 2:
            orders.append(extra)
            extra = ba if extra == ab else ab
        rng.shuffle(orders)
        yield orders


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--baseline", type=Path, help="path to the baseline executable")
    parser.add_argument("--candidate", type=Path, help="path to the candidate executable")
    parser.add_argument("--seed", action="append", type=int,
                        help=f"fixture seed, repeatable (default: {', '.join(map(str, DEFAULT_SEEDS))})")
    parser.add_argument("--rounds", default=1, type=int, help="paired rounds per seed (default: 1)")
    parser.add_argument("--describe", action="store_true", help="generate and list temporary fixtures; run no binaries")
    parser.add_argument("--worktrees", action="store_true",
                        help="include clean and dirty Git linked checkouts with a zero-day cutoff")
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("--rounds must be at least 1")
    seeds = args.seed or DEFAULT_SEEDS
    binaries = {}
    if not args.describe:
        for side in ("baseline", "candidate"):
            path = getattr(args, side)
            if path is None or not path.is_file() or not os.access(path, os.X_OK):
                parser.error(f"--{side} must point to an executable file")
            binaries[side] = path.resolve()

    with tempfile.TemporaryDirectory(prefix="buildshed-bench-") as directory:
        temp = Path(directory).resolve()
        home = temp / "home"
        home.mkdir()
        env = {key: value for key, value in os.environ.items() if not key.upper().startswith("GIT_")}
        env.update(HOME=str(home), XDG_CONFIG_HOME=str(home), LC_ALL="C")
        if args.describe:
            for index, seed in enumerate(seeds):
                describe(temp / f"fixture-{index}", seed, env, args.worktrees)
            return

        print("                    command   baseline     candidate   paired ratio (candidate / baseline)",
              flush=True)
        samples = []
        for seed, orders in zip(seeds, execution_orders(seeds, args.rounds)):
            seed_samples = []
            for round_number, order in enumerate(orders, start=1):
                sample = benchmark_pair(binaries, seed, round_number, order, env, temp, args.worktrees)
                seed_samples.append(sample)
                samples.append(sample)
            suffix = " (holdout)" if seed == HOLDOUT else ""
            print_timings(f"Seed {seed}{suffix}", seed_samples)
        print_timings(f"All ({len(samples)} pairs)", samples)
        print("Verified identical scan stdout, reported deletions, and expected file trees.")


if __name__ == "__main__":
    try:
        main()
    except (OSError, RuntimeError, subprocess.TimeoutExpired) as error:
        sys.exit(f"bench: {error}")
