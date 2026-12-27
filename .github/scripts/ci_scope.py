"""Decide whether a CI run needs the platform jobs or the dependency audit, and judge
the aggregate result.

The browser's platform jobs are skipped only when every file the change touches is
Markdown documentation that no build, test or package reads, or lies in the own
engine's package while the browser does not use that package yet. The dependency
audit is skipped only for a pull request that changes nothing Cargo resolves or
audits, and none of our records of libraries. Anything else, and any doubt (an unknown event, a missing or all-zero base
commit, an empty or failed diff, an unreadable manifest), runs everything.

    ci_scope.py scope    # reads EVENT, BASE, HEAD; writes full= and engine=true|false to GITHUB_OUTPUT
    ci_scope.py deps     # reads EVENT, BASE, HEAD; writes deps=true|false to GITHUB_OUTPUT
    ci_scope.py result SCOPE_RESULT FULL WINDOWS_RESULT RELEASE_RESULT [LINUX_RESULT [ARCH_RESULT]]
    ci_scope.py engine-result ENGINE ENGINE_LINUX_RESULT ENGINE_WINDOWS_RESULT

The engine jobs run when a change touches the own engine's package, the page
program (page/), the package it shares with the browser (page-bridge/), the reader
of web addresses (web-address/), the request rules (request-rules/), the library that
fetches (fetching/), the network program (network/) or anything that builds them (the workspace manifest and lock
file, the toolchain, Cargo configuration, this script, the CI workflow or the action that
checks the saved pages), and on
every run that is not diffed.

Standard library only. Unit tests: validation/test_ci_scope.py.
"""

import os
import re
import subprocess
import sys

# Copied into the portable package and the installer; tests/windows_package.ps1
# checks their links. validation/test_ci_scope.py keeps this list equal to
# packaging/windows/package.ps1.
PACKAGED_DOCS = frozenset(
    {"README.md", "CHANGELOG.md", "SECURITY.md", "VALIDATION.md", "INSTALL_WINDOWS.md"}
)
_PACKAGED_LOWER = frozenset(name.lower() for name in PACKAGED_DOCS)
# Events whose change set is a pull request or a push to main. Anything else, such
# as workflow_dispatch, always runs everything.
DIFFED_EVENTS = frozenset({"pull_request", "push"})
# The own engine's package. Until the browser depends on it, a change inside it
# cannot break the browser, so it does not need the browser's platform jobs; its
# own jobs decide for it. Once the browser's manifest names this folder as a path
# dependency, engine changes run everything again.
ENGINE_DIR = "engine/"
# Engine files the browser itself builds in or packages: the own engine's test
# pages and fonts (src/own_engine.rs, packaging/windows/package.ps1). A change to
# them always runs the browser's platform jobs.
ENGINE_FILES_IN_BROWSER = ("engine/pages/", "engine/fonts/")
# What the engine jobs build besides the engine. The browser depends on
# page-bridge/, web-address/ and request-rules/, and its tests use fetching/tests/server/
# and the network program, so changes to any also run the browser's platform jobs.
ENGINE_JOB_DIRS = (
    ENGINE_DIR, "page/", "page-bridge/", "web-address/", "request-rules/", "fetching/",
    "network/",
)
_ENGINE_PATH_DEPENDENCY = re.compile(r"""path\s*=\s*["'](?:\./)?engine/?["']""")
# Files that change which crates Cargo resolves, how they are audited, or what we say
# about them (docs/library-records.md).
DEPENDENCY_FILES = frozenset({"Cargo.toml", "Cargo.lock"})
DEPENDENCY_PREFIXES = (".cargo/", "rust-toolchain", "supply-chain/")
ENGINE_SETUP = frozenset(
    {"Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".github/workflows/ci.yml",
     ".github/scripts/ci_scope.py", ".github/actions/saved-pages/action.yml"}
)
AUDIT_SETUP = frozenset(
    {".github/workflows/security.yml", ".github/scripts/ci_scope.py",
     ".github/scripts/library_records.py", "docs/library-records.md"}
)


def is_docs_only(paths):
    """True only for a non-empty change made entirely of unpackaged Markdown."""
    if not paths:
        return False
    for path in paths:
        if not path or "\\" in path or not path.lower().endswith(".md"):
            return False
        # Windows file names ignore case, so "readme.md" is still the packaged file.
        if path.lower() in _PACKAGED_LOWER:
            return False
    return True


def browser_uses_engine(manifest):
    """True when the browser's Cargo.toml names the engine folder as a path dependency."""
    return bool(_ENGINE_PATH_DEPENDENCY.search(manifest))


def is_engine_or_docs_only(paths, engine_in_browser):
    """True for a non-empty change of unpackaged Markdown and engine files only, while
    the browser does not use the engine."""
    if not paths or engine_in_browser:
        return is_docs_only(paths)
    rest = [
        p
        for p in paths
        if not (
            p.startswith(ENGINE_DIR)
            and not p.startswith(ENGINE_FILES_IN_BROWSER)
            and "\\" not in p
        )
    ]
    if len(rest) == len(paths):
        return is_docs_only(paths)
    # Engine files alone, or engine files plus documentation.
    return not rest or is_docs_only(rest)


def touches_dependencies(paths):
    """True when a change could alter the resolved crates or the audit itself."""
    if not paths:
        return True
    for path in paths:
        if not path or "\\" in path:
            return True
        if path.rsplit("/", 1)[-1] in DEPENDENCY_FILES:
            return True
        if path.startswith(DEPENDENCY_PREFIXES) or path in AUDIT_SETUP:
            return True
    return False


def _usable_commit(sha):
    return bool(sha) and len(sha) == 40 and set(sha) != {"0"} and all(
        c in "0123456789abcdef" for c in sha.lower()
    )


def changed_paths(base, head, run=subprocess.run):
    """Files that differ between the merge base of `base` and `head`, and `head`.

    Renames are listed as a deletion and an addition, so moving code into a
    Markdown file still names the code path.
    """
    result = run(
        ["git", "diff", "--no-renames", "--name-only", "-z", f"{base}...{head}"],
        capture_output=True,
        check=True,
    )
    return [p for p in result.stdout.decode("utf-8").split("\0") if p]


def manifest_at(head, run=subprocess.run):
    """The browser's Cargo.toml as of `head`."""
    result = run(["git", "show", f"{head}:Cargo.toml"], capture_output=True, check=True)
    return result.stdout.decode("utf-8")


def full_run_needed(event, base, head, diff=changed_paths, manifest=manifest_at):
    if event not in DIFFED_EVENTS or not (_usable_commit(base) and _usable_commit(head)):
        return True
    try:
        return not is_engine_or_docs_only(diff(base, head), browser_uses_engine(manifest(head)))
    except Exception:  # noqa: BLE001 - any failure to classify runs everything
        return True


def touches_engine(paths):
    """True when a change could alter what the engine jobs build or test."""
    if not paths:
        return True
    for path in paths:
        if not path or "\\" in path:
            return True
        if path.startswith((*ENGINE_JOB_DIRS, ".cargo/")) or path in ENGINE_SETUP:
            return True
    return False


def engine_run_needed(event, base, head, diff=changed_paths):
    if event not in DIFFED_EVENTS or not (_usable_commit(base) and _usable_commit(head)):
        return True
    try:
        return touches_engine(diff(base, head))
    except Exception:  # noqa: BLE001 - any failure to classify runs the engine jobs
        return True


def engine_verdict(needed, linux_result, windows_result):
    """Success only if the engine jobs ran and passed when needed, and were skipped
    otherwise."""
    if needed not in ("true", "false"):
        return False
    expected = "success" if needed == "true" else "skipped"
    return linux_result == expected and windows_result == expected


def audit_needed(event, base, head, diff=changed_paths):
    """Pull requests that change no dependency skip the audit; every other run audits,
    because new advisories appear without any change here."""
    if event != "pull_request" or not (_usable_commit(base) and _usable_commit(head)):
        return True
    try:
        return touches_dependencies(diff(base, head))
    except Exception:  # noqa: BLE001 - any failure to classify audits
        return True


def verdict(scope_result, full, windows_result, release_result, *other_results):
    """The aggregate "CI result": success only if every job that had to run passed.

    Any other jobs given (Linux, then the Arch package) are judged like the
    Windows ones."""
    if scope_result != "success" or full not in ("true", "false"):
        return False
    expected = "success" if full == "true" else "skipped"
    results = [windows_result, release_result, *other_results]
    return all(result == expected for result in results)


def main(argv):
    decisions = {
        "scope": (("full", full_run_needed), ("engine", engine_run_needed)),
        "deps": (("deps", audit_needed),),
    }
    if len(argv) == 2 and argv[1] in decisions:
        lines = []
        for name, decide in decisions[argv[1]]:
            try:
                needed = decide(
                    os.environ.get("EVENT", ""),
                    os.environ.get("BASE", ""),
                    os.environ.get("HEAD", ""),
                )
            except Exception:  # noqa: BLE001
                needed = True
            lines.append(f"{name}={'true' if needed else 'false'}")
        print("\n".join(lines))
        output = os.environ.get("GITHUB_OUTPUT")
        if output:
            with open(output, "a", encoding="utf-8") as handle:
                handle.write("".join(line + "\n" for line in lines))
        return 0
    if len(argv) == 5 and argv[1] == "engine-result":
        ok = engine_verdict(*argv[2:])
        print(f"engine={argv[2]} linux={argv[3]} windows={argv[4]}: "
              f"{'success' if ok else 'failure'}")
        return 0 if ok else 1
    if len(argv) in (6, 7, 8) and argv[1] == "result":
        ok = verdict(*argv[2:])
        names = ("linux", "arch")
        others = "".join(f" {name}={value}" for name, value in zip(names, argv[6:]))
        print(f"scope={argv[2]} full={argv[3]} windows={argv[4]} release={argv[5]}{others}: "
              f"{'success' if ok else 'failure'}")
        return 0 if ok else 1
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
