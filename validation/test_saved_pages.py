"""The saved pages of real sites are checked on every engine pull request, every night and
before a release, and nothing of them gets out of the run (decision record 0013).

These checks read the workflow files as text; they run nothing.
"""
from pathlib import Path
import re
import unittest

REPO = Path(__file__).resolve().parents[1]
WORKFLOWS = REPO / '.github' / 'workflows'
ACTION = (REPO / '.github' / 'actions' / 'saved-pages' / 'action.yml').read_text(encoding='utf-8')
STEPS = re.split(r'^    - ', ACTION, flags=re.M)[1:]
FOLDER = 'saved-pages-private'


def workflow(name):
    return (WORKFLOWS / f'{name}.yml').read_text(encoding='utf-8')


def job(text, name):
    match = re.search(rf'^  {name}:\n(.*?)(?=^  [a-z-]+:\n|\Z)', text, re.M | re.S)
    if match is None:
        raise AssertionError(f'there is no {name} job')
    return match.group(1)


def step(words):
    found = [step for step in STEPS if words in step]
    if len(found) != 1:
        raise AssertionError(f'{len(found)} steps have {words!r}')
    return found[0]


class SavedPagesTests(unittest.TestCase):
    def test_every_job_that_needs_them_checks_them(self):
        for name, jobs, without_key, others in [
            # Only pull requests may do without it, as those from forks have to.
            ('ci', ['engine-linux', 'engine-windows'],
             "${{ github.event_name == 'pull_request' && 'skip' || 'fail' }}", ['engine-speed']),
            ('engine-nightly', ['full', 'memory'], 'fail', []),
            ('release', ['engine'], 'fail', []),
        ]:
            text = workflow(name)
            use = ('uses: ./.github/actions/saved-pages\n'
                   '        with:\n'
                   '          key: ${{ secrets.SAVED_PAGES_KEY }}\n'
                   f'          without-key: {without_key}\n')
            for each in jobs:
                self.assertIn(use, job(text, each), f'{name}: {each}')
                self.assertNotIn('only-speed', job(text, each), f'{name}: {each}')
            # And nothing else is given the key.
            self.assertEqual(text.count('SAVED_PAGES_KEY'), len(jobs + others), name)

    def test_memory_is_measured_on_windows_at_both_zooms_but_for_pull_requests(self):
        measure = step('-- memory')
        self.assertIn("runner.os == 'Windows'", measure)
        # Also when a page looks wrong, so that one run says all there is to say.
        self.assertIn('!cancelled()', measure)
        self.assertIn("inputs.both-zooms == 'true' && '--both-zooms' || ''", measure)
        # The page program as people get it, without the ways in for tests.
        self.assertIn('cargo build --release --locked -p rust-browser-page\n', measure)
        self.assertIn('cargo run --release --locked -p own-engine-saved-pages '
                      '--no-default-features -- memory $ZOOMS\n', measure)
        self.assertIn(f'SAVED_PAGES: ${{{{ github.workspace }}}}/{FOLDER}\n', measure)
        self.assertIn("default: 'false'", ACTION)
        both = "          both-zooms: 'true'\n"
        nightly = job(workflow('engine-nightly'), 'memory')
        self.assertIn('runs-on: windows-latest', nightly)
        self.assertIn(both, nightly)
        self.assertIn(both, job(workflow('release'), 'engine'))
        self.assertNotIn('both-zooms', workflow('ci'))

    def test_pull_requests_report_the_speed_before_and_after_and_never_fail_for_it(self):
        ci = workflow('ci')
        speed = job(ci, 'engine-speed')
        self.assertIn("if: github.event_name == 'pull_request' "
                      "&& needs.scope.outputs.engine == 'true'\n", speed)
        self.assertIn('runs-on: windows-latest', speed)
        # The commit that the change is compared with has to be there.
        self.assertIn('fetch-depth: 2', speed)
        self.assertIn("only-speed: 'true'\n", speed)
        self.assertIn('continue-on-error: true\n', speed)
        self.assertEqual(ci.count('continue-on-error'), 1)
        self.assertNotIn('engine-speed', job(ci, 'result'))
        measure = step('speed --report-only')
        self.assertIn("inputs.only-speed == 'true'", measure)
        self.assertEqual(measure.count('--report-only'), 2)
        self.assertLess(measure.index('--save='), measure.index('--before='))
        self.assertIn('HEAD^1', measure)
        # In one target folder for both, Cargo takes the programs from before for the new ones.
        self.assertNotIn('CARGO_TARGET_DIR:', measure)
        # Nothing else runs in that job, and it runs in no other.
        for command in ['judge', 'tasks', 'memory $ZOOMS']:
            self.assertIn("inputs.only-speed != 'true'", step(f'-- {command}'))
        self.assertIn("default: 'false'", ACTION.split('only-speed:', 1)[1])

    def test_without_the_key_there_is_a_note_and_nothing_else_runs(self):
        note = step('::notice')
        self.assertIn("if: inputs.key == ''", note)
        self.assertIn('GITHUB_STEP_SUMMARY', note)
        self.assertIn('exit 1', note)
        for other in STEPS:
            if other is not note:
                self.assertIn("inputs.key != ''", other)

    def test_the_pages_are_fetched_with_the_key_and_no_failure_is_passed_over(self):
        fetch = step('actions/checkout@')
        self.assertIn('repository: Niithursan/RustBrowser-saved-pages', fetch)
        self.assertIn('ssh-key: ${{ inputs.key }}', fetch)
        self.assertIn('persist-credentials: false', fetch)
        self.assertIn(f'path: {FOLDER}\n', fetch)
        self.assertIn(re.search(r'actions/checkout@\S+', fetch).group(0), workflow('ci'))
        self.assertNotIn('continue-on-error', ACTION)

    def test_the_program_reports_numbers_only(self):
        for command in ['judge', 'tasks']:
            check = step(f'-- {command}')
            self.assertIn('cargo run --release --locked -p own-engine-saved-pages '
                          f'--no-default-features -- {command}\n', check)
            self.assertIn(f'SAVED_PAGES: ${{{{ github.workspace }}}}/{FOLDER}\n', check)
            # Both systems do it.
            self.assertNotIn('runner.os', check)
        # Also when a page looks wrong, so that one run says all there is to say.
        self.assertIn('!cancelled()', step('-- tasks'))

    def test_nothing_of_them_is_kept(self):
        """Caches can be read by pull requests from anywhere, artifacts by everybody."""
        self.assertIn('if: always()', step(f'rm -rf {FOLDER}'))
        self.assertIsNone(re.search(r'upload-artifact|actions/cache|rust-cache', ACTION))
        for path in WORKFLOWS.glob('*.yml'):
            self.assertNotIn(FOLDER, path.read_text(encoding='utf-8'), path.name)
        # Build folders are cached.
        self.assertFalse(FOLDER.startswith('target'))


if __name__ == '__main__':
    unittest.main()
