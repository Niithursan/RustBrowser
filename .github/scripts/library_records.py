"""Check what `cargo vet` cannot see about our own records of libraries.

    library_records.py    # needs cargo; run it after `cargo vet`

`cargo vet` (supply-chain/) fails when a library of the own engine's programs has neither
a published review nor an entry of ours with the criterion "known". This makes such an
entry mean something: docs/library-records.md has to have a row for exactly that version,
in a section that says who makes the library, why we trust it, how much `unsafe` and C it
has, and its past flaws. And no library that is in the programs may be there by an
exemption; `cargo vet regenerate exemptions` would write one without asking.

Unit tests: validation/test_library_records.py.
"""

import pathlib
import re
import subprocess
import sys
import tomllib

REPO = pathlib.Path(__file__).resolve().parents[2]
# The programs that read bytes from strangers, and what the browser itself uses for them.
PROGRAMS = ("rust-browser-page", "rust-browser-network", "page-bridge", "request-rules",
            "web-address")
TARGETS = ("x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu")
PARTS = ("Who makes", "Why we trust", "`unsafe` and C", "Past flaws")
_PACKAGE = re.compile(r"^(\S+) v(\S+)(.*)$", re.M)


def sections(doc):
    """The text of each "## " section."""
    return re.split(r"^## ", doc, flags=re.M)[1:]


def record_problems(store, doc):
    """What is wrong with our entries in supply-chain/audits.toml."""
    problems = [f"{name}: {kind} are not used here; write a record for the version"
                for kind in ("trusted", "wildcard-audits") for name in store.get(kind, {})]
    for name, entries in store.get("audits", {}).items():
        for entry in entries:
            version = entry.get("version")
            if entry.get("criteria") != "known" or not version:
                problems.append(f"{name}: an entry of ours is a record: one version, "
                                'with the criterion "known"')
                continue
            row = f"| `{name}` | {version} |"
            section = next((text for text in sections(doc) if row in text), None)
            if section is None:
                problems.append(f"{name} {version} has no row in docs/library-records.md")
                continue
            problems += [f'{name} {version}: its record lacks "{part}"'
                         for part in PARTS if f"\n**{part}" not in section]
    return problems


def exemption_problems(config, own_packages, built):
    """What in supply-chain/config.toml would let a library in the programs through."""
    problems = [] if built else ["no library was found in the programs"]
    policy = config.get("policy", {})
    problems += [f'{name}: its policy has to ask for "known"'
                 for name in sorted(own_packages) if policy.get(name, {}).get("criteria") != "known"]
    problems += [f"{name} {entry['version']} is in the own engine's programs: write a record "
                 "in place of its exemption"
                 for name, entries in config.get("exemptions", {}).items()
                 for entry in entries if (name, entry["version"]) in built]
    return problems


def packages(tree):
    """Our own packages, and the libraries with their versions, in `cargo tree` output."""
    own, libraries = set(), set()
    for name, version, rest in _PACKAGE.findall(tree):
        # Only a package of ours is named with its folder.
        if re.search(r"\(.*[/\\].*\)", rest):
            own.add(name)
        else:
            libraries.add((name, version))
    return own, libraries


def built_packages():
    """What the programs contain on Windows and Linux, and what builds them."""
    own, libraries = set(), set()
    for target in TARGETS:
        parts = ["cargo", "tree", "--locked", "--target", target, "--edges", "normal,build",
                 "--prefix", "none", "--no-dedupe"]
        for program in PROGRAMS:
            parts += ["--package", program]
        tree = subprocess.run(parts, cwd=REPO, check=True, capture_output=True).stdout
        for all_of_them, found in zip((own, libraries), packages(tree.decode("utf-8"))):
            all_of_them |= found
    return own, libraries


def main():
    def read(path):
        return (REPO / path).read_text(encoding="utf-8")

    own, built = built_packages()
    problems = record_problems(
        tomllib.loads(read("supply-chain/audits.toml")), read("docs/library-records.md"))
    problems += exemption_problems(tomllib.loads(read("supply-chain/config.toml")), own, built)
    for problem in problems:
        print(problem, file=sys.stderr)
    if problems:
        print("\ndocs/library-records.md says how to write a record.", file=sys.stderr)
        return 1
    print(f"{len(built)} libraries in the own engine's programs: each has a record or a review.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
