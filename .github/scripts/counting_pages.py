"""Refuse a change that takes a saved page off the pages that count without a reason.

`engine/tests/saved-pages/counting.txt` says which saved pages have to pass. A page that
counts leaves only with a written reason, `left REASON` (issue #248), and the check itself
sees only the new list. This compares it with the list the change started from:

    BASE=<commit> HEAD=<commit> python3 .github/scripts/counting_pages.py

Without a usable BASE (a run by hand, a new branch) there is nothing to compare with. A
list that cannot be read at HEAD fails.
"""
import os
import subprocess
import sys

LIST = "engine/tests/saved-pages/counting.txt"


def standings(text):
    """What the list says of each page: `counts`, `waits` or `left REASON`."""
    lines = [line.strip() for line in text.splitlines()]
    pairs = [line.partition(" ") for line in lines if line and not line.startswith("#")]
    return {name: rest.strip() for name, _, rest in pairs}


def gone_quietly(before, after):
    """The pages that counted before and neither count now nor left with a reason."""
    def is_fine(now):
        word, _, reason = now.partition(" ")
        return now == "counts" or (word == "left" and reason.strip() != "")
    now = standings(after)
    counted = [name for name, was in standings(before).items() if was == "counts"]
    return [name for name in counted if not is_fine(now.get(name, ""))]


def git(*arguments):
    result = subprocess.run(["git", *arguments], capture_output=True, check=True)
    return result.stdout.decode("utf-8")


def main():
    base, head = os.environ.get("BASE", ""), os.environ.get("HEAD", "")
    if len(base) != 40 or set(base) == {"0"}:
        print("There is no commit to compare the list with.")
        return 0
    start = git("merge-base", base, head).strip()
    if not git("ls-tree", "--name-only", start, "--", LIST):
        print("There was no list before.")
        return 0
    quietly = gone_quietly(git("show", f"{start}:{LIST}"), git("show", f"{head}:{LIST}"))
    for name in quietly:
        print(f"::error file={LIST}::{name} counted. It may only leave with a written "
              f"reason: {name} left REASON")
    return 1 if quietly else 0


if __name__ == "__main__":
    sys.exit(main())
