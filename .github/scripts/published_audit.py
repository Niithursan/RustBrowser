"""Check the newest published version for known flaws in its libraries.

    published_audit.py    # needs git, gh (with GH_TOKEN in CI) and cargo-audit

`main` may have fixed what people still run, so this audits the Cargo.lock of the newest
release on GitHub, not the one here. It fails for every advisory, unless
.github/published-advisories.toml says for exactly that version why it does not affect it,
and so stays red until a version without the flaw is out. A library release that was
withdrawn from crates.io ("yanked") is only shown: that is no advisory, and nobody could
note it. What .cargo/audit.toml sets aside for `main` is set aside here too.

Unit tests: validation/test_published_audit.py.
"""

import datetime
import pathlib
import re
import subprocess
import sys
import tempfile
import tomllib

REPO = pathlib.Path(__file__).resolve().parents[2]
NOTES = REPO / ".github" / "published-advisories.toml"
_TAG = re.compile(r"v(\d+\.\d+\.\d+)")
_FIELDS = {
    "version": re.compile(r"\d+\.\d+\.\d+"),
    "advisory": re.compile(r"RUSTSEC-\d{4}-\d{4}"),
    "library": re.compile(r"[A-Za-z0-9_-]+"),
    "reason": re.compile(r".*\S.*", re.S),
}


class BadNote(ValueError):
    """A note that does not say everything it must."""


def noted(text, tag):
    """The advisories that the notes in `text` set aside for the release `tag`."""
    release = _TAG.fullmatch(tag)
    if not release:
        raise ValueError(f"not a release tag: {tag!r}")
    notes = tomllib.loads(text)
    if set(notes) - {"note"}:
        raise BadNote("only [[note]] entries belong in the notes")
    seen = set()
    for note in notes.get("note", []):
        if set(note) != {*_FIELDS, "noted"} or type(note["noted"]) is not datetime.date:
            raise BadNote(f"a note needs {', '.join(_FIELDS)} and noted (a date): {note}")
        for field, form in _FIELDS.items():
            if not (isinstance(note[field], str) and form.fullmatch(note[field])):
                raise BadNote(f"{field} of a note is not as expected: {note}")
        key = (note["version"], note["advisory"])
        if key in seen:
            raise BadNote(f"noted twice: {key}")
        seen.add(key)
    return [advisory for version, advisory in sorted(seen) if version == release[1]]


def command(lock, ignored):
    """The audit of the lock file `lock` without the advisories `ignored`."""
    parts = ["cargo", "audit", "--file", lock, "--deny", "unmaintained", "--deny", "unsound"]
    for advisory in ignored:
        parts += ["--ignore", advisory]
    return parts


def _output(*parts):
    return subprocess.run(parts, cwd=REPO, check=True, capture_output=True).stdout


def main():
    # The newest release that is neither a draft nor a pre-release.
    latest = ["gh", "api", "repos/{owner}/{repo}/releases/latest", "--jq", ".tag_name"]
    tag = _output(*latest).decode().strip()
    ignored = noted(NOTES.read_text(encoding="utf-8"), tag)
    print(f"Newest published version: {tag}")
    print(f"Noted as not affecting it: {', '.join(ignored) or 'none'}", flush=True)
    with tempfile.TemporaryDirectory() as folder:
        lock = pathlib.Path(folder) / "Cargo.lock"
        lock.write_bytes(_output("git", "show", f"refs/tags/{tag}:Cargo.lock"))
        result = subprocess.run(command(str(lock), ignored), cwd=REPO).returncode
    if result:
        print(f"\nFind out whether {tag} really uses the affected part. If it does, SECURITY.md "
              "says how soon a fixed version should follow. If it does not, note the reason in "
              ".github/published-advisories.toml.", file=sys.stderr)
    return result


if __name__ == "__main__":
    sys.exit(main())
