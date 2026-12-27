"""A saved page that counts leaves the list only with a written reason."""
import importlib.util
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[1]
SCRIPT = REPO / '.github' / 'scripts' / 'counting_pages.py'
SPEC = importlib.util.spec_from_file_location('counting_pages', SCRIPT)
counting_pages = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(counting_pages)


class CountingPagesTests(unittest.TestCase):
    def test_a_page_that_counts_stays_or_says_why_it_left(self):
        before = '# Remark\n\none counts\ntwo waits\n'
        for after, quietly in [
            ('one counts\ntwo counts\n', []),
            ('one left  the site is gone\ntwo waits\n', []),
            ('one waits\ntwo waits\n', ['one']),
            ('one left\ntwo waits\n', ['one']),
            ('two waits\n', ['one']),
            ('# one counts\ntwo waits\n', ['one']),
        ]:
            self.assertEqual(counting_pages.gone_quietly(before, after), quietly, after)

    def test_the_program_compares_the_two_ends_of_a_change(self):
        with tempfile.TemporaryDirectory() as folder:
            def git(*arguments):
                names = ['-c', 'user.name=Test', '-c', 'user.email=test@example.invalid']
                result = subprocess.run(['git', *names, *arguments], cwd=folder, check=True,
                                        capture_output=True, text=True)
                return result.stdout.strip()

            def commit(text, name='counting.txt'):
                file = Path(folder, 'engine/tests/saved-pages', name)
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text(text, encoding='utf-8')
                git('add', '.')
                git('commit', '-q', '-m', 'list')
                return git('rev-parse', 'HEAD')

            def run(base, head):
                return subprocess.run([sys.executable, str(SCRIPT)], cwd=folder,
                                      env={**os.environ, 'BASE': base, 'HEAD': head},
                                      capture_output=True, text=True)

            git('init', '-q')
            git('commit', '-q', '--allow-empty', '-m', 'start')
            empty = git('rev-parse', 'HEAD')
            counts, waits = commit('one counts\n'), commit('one waits\n')
            left = commit('one left the site is gone\n')
            self.assertEqual(run(empty, waits).returncode, 0)
            self.assertEqual(run('0' * 40, waits).returncode, 0)
            self.assertEqual(run(counts, left).returncode, 0)
            refused = run(counts, waits)
            self.assertEqual(refused.returncode, 1)
            self.assertIn('one left REASON', refused.stdout)

            # The same for the list of pages that have to meet their memory budget.
            start = git('rev-parse', 'HEAD')
            within = commit('one@100 counts\none@150 waits\n', 'memory.txt')
            over = commit('one@100 waits\none@150 counts\n', 'memory.txt')
            self.assertEqual(run(start, over).returncode, 0)
            refused = run(within, over)
            self.assertEqual(refused.returncode, 1)
            self.assertIn('one@100 left REASON', refused.stdout)
            self.assertNotIn('one@150', refused.stdout)

            # And for the reading tasks.
            well = commit('one/links counts\none/zoom waits\n', 'tasks.txt')
            worse = commit('one/links waits\none/zoom waits\n', 'tasks.txt')
            refused = run(well, worse)
            self.assertEqual(refused.returncode, 1)
            self.assertIn('one/links left REASON', refused.stdout)

    def test_ci_runs_it_where_the_base_is_known(self):
        text = (REPO / '.github' / 'workflows' / 'ci.yml').read_text(encoding='utf-8')
        scope = text[text.index('  scope:\n'):text.index('  linux:\n')]
        self.assertIn('run: python3 .github/scripts/counting_pages.py\n', scope)
        self.assertIn('fetch-depth: 0', scope)


if __name__ == '__main__':
    unittest.main()
