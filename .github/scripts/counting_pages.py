"""Refuse a change that takes a saved page off the pages that count without a reason.

In `engine/tests/saved-pages/`, `counting.txt` says which saved pages have to pass,
`memory.txt` which have to meet their memory budget, as `NAME@ZOOM`, and `tasks.txt` which
reading tasks have to go well, as `NAME/TASK`. A page or task that counts leaves only with a
written reason, `left REASON` (issues #248, #250 and #251), and the checks themselves see only
the new lists. This compares them with those the change started from:

    BASE=<commit> HEAD=<commit> python3 .github/scripts/counting_pages.py

Without a usable BASE (a run by hand, a new branch) there is nothing to compare with. A
list that cannot be read at HEAD fails.
"""
import os
import subprocess
import sys

LISTS = [f"engine/tests/saved-pages/{name}.txt" for name in ("counting", "memory", "tasks")]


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
    is_fine = True
    for path in LISTS:
        if not git("ls-tree", "--name-only", start, "--", path):
            print(f"There was no {path} before.")
            continue
        for name in gone_quietly(git("show", f"{start}:{path}"), git("show", f"{head}:{path}")):
            is_fine = False
            print(f"::error file={path}::{name} counted. It may only leave with a written "
                  f"reason: {name} left REASON")
    return 0 if is_fine else 1


if __name__ == "__main__":
    sys.exit(main())
