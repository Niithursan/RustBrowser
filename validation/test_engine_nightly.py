"""The nightly engine workflow runs every public page and fuzzes every reader, and can
neither write to the repository nor block anything.

These checks read the workflow files as text and the fuzz package; they run nothing.
"""
from pathlib import Path
import re
import unittest

REPO = Path(__file__).resolve().parents[1]
WORKFLOWS = REPO / '.github' / 'workflows'
NIGHTLY = (WORKFLOWS / 'engine-nightly.yml').read_text(encoding='utf-8')
CI = (WORKFLOWS / 'ci.yml').read_text(encoding='utf-8')
FUZZ = REPO / 'engine' / 'fuzz'
READERS = {'html', 'css', 'png', 'jpeg', 'gif', 'data', 'address', 'encoding', 'gzip',
           'answer', 'picture', 'network', 'page'}
CRASHES = REPO / 'engine' / 'tests' / 'crashes'
# Those of the other packages are with them.
CRASHES_ELSEWHERE = {
    'network': REPO / 'page-bridge' / 'tests' / 'crashes' / 'network',
    'page': REPO / 'page-bridge' / 'tests' / 'crashes' / 'page',
    'answer': REPO / 'fetching' / 'tests' / 'crashes' / 'answer',
    'picture': REPO / 'request-rules' / 'tests' / 'crashes' / 'picture',
}


def job(name):
    match = re.search(rf'^  {name}:\n(.*?)(?=^  [a-z-]+:\n|\Z)', NIGHTLY, re.M | re.S)
    if match is None:
        raise AssertionError(f'engine-nightly.yml has no {name} job')
    return match.group(1)


class WorkflowTests(unittest.TestCase):
    def test_it_runs_every_night_and_when_asked(self):
        triggers = re.search(r'^on:\n(.*?)^permissions:', NIGHTLY, re.M | re.S).group(1)
        self.assertEqual(re.findall(r'^  (\w+):', triggers, re.M), ['schedule', 'workflow_dispatch'])
        self.assertRegex(triggers, r"- cron: '\d+ \d+ \* \* \*'")

    def test_it_can_only_read_the_repository(self):
        self.assertEqual(re.findall(r'^ *permissions:.*\n((?: +[a-z-]+: \w+\n)+)', NIGHTLY, re.M),
                         ['  contents: read\n'])
        # The key that reads the saved pages, and nothing else (test_saved_pages.py).
        self.assertEqual(set(re.findall(r'secrets\.(\w+)', NIGHTLY)), {'SAVED_PAGES_KEY'})
        self.assertNotIn('github.token', NIGHTLY)
        self.assertEqual(NIGHTLY.count('actions/checkout@'), NIGHTLY.count('persist-credentials: false'))

    def test_every_action_is_one_that_ci_already_pins(self):
        def pins(text):
            return {(name, pin) for name, pin in re.findall(r'uses: ([\w-]+/[\w-]+)[\w/-]*@(\S+)', text)}
        self.assertTrue(pins(NIGHTLY))
        self.assertLessEqual(pins(NIGHTLY), pins(CI))

    def test_the_full_run_draws_every_page_on_linux(self):
        full = job('full')
        self.assertIn('runs-on: ubuntu-24.04', full)
        self.assertIn('cargo run --release --locked -p own-engine-layout-tests -- --fetch --full', full)

    def test_both_builds_that_fetch_meet_the_test_server_on_both_systems(self):
        requests = job('requests')
        self.assertIn('os: [windows-latest, ubuntu-24.04]', requests)
        self.assertIn('run: cargo test -p request-rules -p fetching --locked\n', requests)
        self.assertIn('run: cargo test -p fetching --features test-server --locked\n', requests)
        self.assertIn('run: cargo test -p fetching --release --locked\n', requests)


    def test_revoked_certificates_are_tried_in_the_lockdown_and_reported(self):
        certificates = job('certificates')
        self.assertIn('runs-on: windows-latest', certificates)
        self.assertIn('PAGE_LOCKDOWN: appcontainer', certificates)
        self.assertIn('cargo test -p rust-browser-network --test certificates --locked '
                      '-- --ignored --nocapture', certificates)
        self.assertIn('GITHUB_STEP_SUMMARY', certificates)


class FuzzTests(unittest.TestCase):
    def test_the_nightly_job_fuzzes_every_reader(self):
        fuzz = job('fuzz')
        readers = re.search(r'reader: \[([^\]]*)\]', fuzz).group(1)
        self.assertEqual({name.strip() for name in readers.split(',')}, READERS)
        self.assertIn('sh engine/fuzz/run.sh "$READER" "$SECONDS_EACH"', fuzz)
        manifest = (FUZZ / 'Cargo.toml').read_text(encoding='utf-8')
        self.assertEqual(set(re.findall(r'^path = "targets/(\w+)\.rs"', manifest, re.M)), READERS)

    def test_a_run_started_by_hand_can_fuzz_for_longer(self):
        fuzz = job('fuzz')
        self.assertIn('SECONDS_EACH: ${{ inputs.fuzz_seconds || 300 }}', fuzz)
        self.assertIn('timeout-minutes: ${{ inputs.fuzz_seconds > 300 && 300 || 25 }}', fuzz)

    def test_the_corpus_is_cached_and_crashes_are_kept(self):
        fuzz = job('fuzz')
        for step in ['actions/cache/restore@', 'actions/cache/save@']:
            self.assertIn(step, fuzz)
        self.assertEqual(fuzz.count('path: engine/fuzz/corpus/${{ matrix.reader }}'), 2)
        self.assertIn('path: engine/fuzz/artifacts/', fuzz)

    def test_every_reader_has_a_dictionary_and_crash_tests(self):
        for reader in READERS:
            self.assertTrue((FUZZ / 'dictionaries' / f'{reader}.txt').is_file(), reader)
            crashes = CRASHES_ELSEWHERE.get(reader, CRASHES / reader)
            self.assertTrue(any(crashes.iterdir()), reader)

    def test_only_fuzzing_uses_nightly_rust(self):
        self.assertRegex((FUZZ / 'rust-toolchain.toml').read_text(encoding='utf-8'),
                         r'channel = "nightly-\d{4}-\d\d-\d\d"')
        self.assertNotIn('nightly', (REPO / 'rust-toolchain.toml').read_text(encoding='utf-8'))
        for workflow in ['ci.yml', 'release.yml']:
            text = (WORKFLOWS / workflow).read_text(encoding='utf-8')
            self.assertNotRegex(text, r'nightly|cargo[ -]fuzz', workflow)
        self.assertNotIn('engine/fuzz', (WORKFLOWS / 'release.yml').read_text(encoding='utf-8'))

    def test_ci_checks_the_fuzzing_package_with_the_repositorys_rust(self):
        # Only through its manifest, from the repository's folder: rustup picks the
        # toolchain by the folder a command runs in.
        mentions = re.findall(r'\S*engine/fuzz\S*', CI)
        self.assertEqual(mentions.count('engine/fuzz/Cargo.toml'), 2)
        self.assertEqual(set(mentions) - {'(engine/fuzz/)'}, {'engine/fuzz/Cargo.toml'})
        self.assertIn('cargo fmt --manifest-path engine/fuzz/Cargo.toml -- --check', CI)
        self.assertIn('cargo clippy --manifest-path engine/fuzz/Cargo.toml --locked '
                      '--all-targets -- -D warnings', CI)


if __name__ == '__main__':
    unittest.main()
