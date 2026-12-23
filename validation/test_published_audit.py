"""The daily check of the newest published version ends red for every advisory but those
that were noted, with a reason, for exactly that version."""
import importlib.util
from pathlib import Path
import re
import sys
import unittest

if sys.version_info < (3, 11):
    raise unittest.SkipTest('needs Python 3.11 or later, which reads TOML')

REPO = Path(__file__).resolve().parents[1]
SCRIPT = REPO / '.github' / 'scripts' / 'published_audit.py'
SPEC = importlib.util.spec_from_file_location('published_audit', SCRIPT)
AUDIT = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(AUDIT)
WORKFLOW = (REPO / '.github' / 'workflows' / 'security.yml').read_text(encoding='utf-8')

NOTE = '''
[[note]]
version = "0.23.0"
advisory = "RUSTSEC-2026-0649"
library = "serde_json"
noted = 2026-12-23
reason = "The optional feature it needs is off."
'''


class NoteTests(unittest.TestCase):
    def test_a_note_counts_only_for_its_version(self):
        self.assertEqual(AUDIT.noted(NOTE, 'v0.23.0'), ['RUSTSEC-2026-0649'])
        self.assertEqual(AUDIT.noted(NOTE, 'v0.24.0'), [])
        self.assertEqual(AUDIT.noted('', 'v0.23.0'), [])

    def test_a_note_without_a_reason_or_with_anything_unexpected_is_refused(self):
        for change in [('reason = "The optional feature it needs is off."', ''),
                       ('"The optional feature it needs is off."', '"  "'),
                       ('RUSTSEC-2026-0649', '*'), ('RUSTSEC-2026-0649', '--version'),
                       ('"0.23.0"', '"v0.23.0"'), ('version =', 'versions ='),
                       ('[[note]]', '[[notes]]')]:
            with self.assertRaises(AUDIT.BadNote, msg=change):
                AUDIT.noted(NOTE.replace(*change), 'v0.23.0')
        with self.assertRaises(AUDIT.BadNote):
            AUDIT.noted(NOTE + NOTE, 'v0.23.0')

    def test_a_version_that_is_no_release_tag_is_refused(self):
        for tag in ['', '0.23.0', 'main', 'v0.23.0; rm', '--output=x']:
            with self.assertRaises(ValueError, msg=tag):
                AUDIT.noted('', tag)


class CommandTests(unittest.TestCase):
    def test_every_advisory_fails_it_and_a_withdrawn_release_only_warns(self):
        command = AUDIT.command('lock', ['RUSTSEC-2026-0649'])
        self.assertEqual(command, ['cargo', 'audit', '--file', 'lock', '--deny', 'unmaintained',
                                   '--deny', 'unsound', '--ignore', 'RUSTSEC-2026-0649'])


class RepositoryTests(unittest.TestCase):
    def test_the_notes_are_readable_and_cover_the_three_for_v0_23_0(self):
        notes = (REPO / '.github' / 'published-advisories.toml').read_text(encoding='utf-8')
        self.assertLessEqual({'RUSTSEC-2026-0649', 'RUSTSEC-2026-0650', 'RUSTSEC-2026-0659'},
                             set(AUDIT.noted(notes, 'v0.23.0')))

    def test_it_runs_every_day_apart_from_the_required_check(self):
        job = re.search(r'^  published:\n(.*?)(?=^  [a-z-]+:\n|\Z)', WORKFLOW, re.M | re.S).group(1)
        self.assertIn("if: github.event_name == 'schedule' || github.event_name == 'workflow_dispatch'", job)
        self.assertIn('python3 .github/scripts/published_audit.py', job)
        self.assertNotIn('continue-on-error', WORKFLOW)
        self.assertRegex(WORKFLOW, r"- cron: '\d+ \d+ \* \* \*'")


if __name__ == '__main__':
    unittest.main()
