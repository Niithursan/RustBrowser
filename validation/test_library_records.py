"""Every library of the own engine's programs that no published review covers has a
record that says what it must, and none slips through as an exemption."""
import importlib.util
from pathlib import Path
import re
import sys
import unittest

if sys.version_info < (3, 11):
    raise unittest.SkipTest('needs Python 3.11 or later, which reads TOML')

import tomllib

REPO = Path(__file__).resolve().parents[1]
SCRIPT = REPO / '.github' / 'scripts' / 'library_records.py'
SPEC = importlib.util.spec_from_file_location('library_records', SCRIPT)
RECORDS = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(RECORDS)
WORKFLOW = (REPO / '.github' / 'workflows' / 'security.yml').read_text(encoding='utf-8')

DOC = '''# Records of libraries

## `png` 0.18.1, for pictures

**Who makes it.** The image-rs project.

**Why we trust it.** Chromium uses it.

| Library | Version | For | `unsafe` blocks |
| --- | --- | --- | ---: |
| `png` | 0.18.1 | Pictures | 0 |
| `flate2` | 1.1.11 | Unpacking | 26 |

**`unsafe` and C.** None.

**Past flaws.** None.
'''


def audit(version, criteria='known'):
    return [{'who': 'Us', 'criteria': criteria, 'version': version}]


class RecordTests(unittest.TestCase):
    def problems(self, audits, doc=DOC):
        return RECORDS.record_problems({'audits': audits}, doc)

    def test_a_recorded_version_passes(self):
        self.assertEqual(self.problems({'png': audit('0.18.1'), 'flate2': audit('1.1.11')}), [])

    def test_a_version_or_library_without_a_row_fails(self):
        self.assertIn('png 0.18.2', self.problems({'png': audit('0.18.2')})[0])
        self.assertIn('gif 0.14.0', self.problems({'gif': audit('0.14.0')})[0])

    def test_a_record_that_leaves_something_out_fails(self):
        for part in ['Who makes', 'Why we trust', '`unsafe` and C', 'Past flaws']:
            found = self.problems({'png': audit('0.18.1')}, DOC.replace(f'**{part}', '**Other'))
            self.assertEqual(len(found), 1, part)
            self.assertIn(part, found[0])

    def test_a_part_in_another_section_does_not_count(self):
        doc = DOC.replace('**Past flaws.** None.', '## Next\n\n**Past flaws.** None.')
        self.assertIn('Past flaws', self.problems({'png': audit('0.18.1')}, doc)[0])

    def test_an_entry_of_ours_that_claims_a_review_or_a_range_fails(self):
        self.assertTrue(self.problems({'png': audit('0.18.1', 'safe-to-deploy')}))
        self.assertTrue(self.problems({'png': [{'criteria': 'known', 'delta': '0.18.0 -> 0.18.1'}]}))
        self.assertTrue(RECORDS.record_problems({'trusted': {'png': [{'criteria': 'known'}]}}, DOC))
        self.assertTrue(RECORDS.record_problems({'wildcard-audits': {'png': [{}]}}, DOC))


CONFIG = '''
[policy.rust-browser-page]
criteria = "known"

[policy.own-engine]
criteria = "known"

[[exemptions.jni]]
version = "0.22.4"
criteria = "known"

[[exemptions.wry]]
version = "0.57.4"
criteria = "listed"
'''


class ExemptionTests(unittest.TestCase):
    def problems(self, *built, config=CONFIG):
        return RECORDS.exemption_problems(
            tomllib.loads(config), {'rust-browser-page', 'own-engine'}, set(built))

    def test_a_library_outside_the_programs_may_be_exempt(self):
        self.assertEqual(self.problems(('png', '0.18.1'), ('jni', '0.21.1')), [])

    def test_a_library_in_the_programs_may_not(self):
        self.assertIn('jni 0.22.4', self.problems(('jni', '0.22.4'))[0])
        self.assertIn('wry 0.57.4', self.problems(('wry', '0.57.4'))[0])

    def test_every_package_of_the_programs_asks_for_known(self):
        self.assertIn('own-engine', self.problems(('png', '0.18.1'), config=CONFIG.replace(
            '[policy.own-engine]\ncriteria = "known"', '[policy.own-engine]\ncriteria = "listed"'))[0])
        self.assertIn('own-engine', self.problems(('png', '0.18.1'), config=CONFIG.replace('policy.own-engine', 'policy.x'))[0])

    def test_a_program_without_any_library_is_not_believed(self):
        self.assertTrue(self.problems())


LOCK = '''
[[package]]
name = "own-engine"
version = "0.1.0"

[[package]]
name = "png"
version = "0.18.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
'''


class SourceTests(unittest.TestCase):
    def problems(self, lock):
        return RECORDS.source_problems(tomllib.loads(lock))

    def test_only_crates_io_and_our_own_packages_are_accepted(self):
        self.assertEqual(self.problems(LOCK), [])
        for source in ['git+https://github.com/x/png#abc', 'registry+https://example.org/index']:
            found = self.problems(LOCK.replace(RECORDS.CRATES_IO, source))
            self.assertEqual(len(found), 1, source)
            self.assertIn('png 0.18.1', found[0])

    def test_a_copy_in_a_folder_and_a_package_of_our_name_from_elsewhere_are_refused(self):
        self.assertIn('png 0.18.1', self.problems(LOCK.replace(f'source = "{RECORDS.CRATES_IO}"', ''))[0])
        self.assertIn('own-engine', self.problems(LOCK.replace(
            '"0.1.0"', '"0.1.0"\nsource = "git+https://github.com/x/own-engine#abc"'))[0])


class TreeTests(unittest.TestCase):
    def test_packages_of_ours_are_told_from_libraries(self):
        tree = ('rust-browser-page v0.1.0 (C:\\code\\page)\nown-engine v0.1.0 (/code/engine)\n'
                'png v0.18.1\nyoke-derive v0.8.4 (proc-macro)\npng v0.18.1 (*)\n\n')
        self.assertEqual(RECORDS.packages(tree), (
            {'rust-browser-page', 'own-engine'}, {('png', '0.18.1'), ('yoke-derive', '0.8.4')}))


class RepositoryTests(unittest.TestCase):
    def test_the_repository_passes_on_the_system_that_runs_this(self):
        self.assertEqual(RECORDS.main(), 0)


class WorkflowTests(unittest.TestCase):
    def test_the_required_check_vets_every_library(self):
        job = re.search(r'^  audit:\n(.*?)(?=^  [a-z-]+:\n|\Z)', WORKFLOW, re.M | re.S).group(1)
        self.assertIn('cargo vet --locked', job)
        self.assertIn('python3 .github/scripts/library_records.py', job)


if __name__ == '__main__':
    unittest.main()
