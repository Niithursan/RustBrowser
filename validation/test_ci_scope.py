"""The CI change classifier skips platform jobs only for unpackaged documentation and
unused engine files, and the audit only for pull requests that change no dependency."""
import importlib.util
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location('ci_scope', REPO / '.github' / 'scripts' / 'ci_scope.py')
SCOPE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SCOPE)
A = 'a' * 40
B = 'b' * 40


class DocsOnlyTests(unittest.TestCase):
    def test_unpackaged_markdown_anywhere_is_docs_only(self):
        self.assertTrue(SCOPE.is_docs_only(['CI.md', 'validation/RELEASE_CRITERIA.md',
                                            'DEVELOPMENT_CHECKPOINT.md', 'docs/x/Notes.MD']))

    def test_packaged_documentation_runs_everything(self):
        for name in sorted(SCOPE.PACKAGED_DOCS):
            self.assertFalse(SCOPE.is_docs_only([name]), name)
            self.assertFalse(SCOPE.is_docs_only(['CI.md', name.lower()]), name)

    def test_anything_that_is_not_markdown_runs_everything(self):
        for path in ['src/app.rs', 'Cargo.lock', 'Cargo.toml', 'build.rs', 'LICENSE',
                     '.github/workflows/ci.yml', '.github/scripts/ci_scope.py',
                     '.github/dependabot.yml', 'tests/windows_package.ps1',
                     'packaging/windows/installer.iss', 'packaging/windows/installer-notice.txt',
                     'validation/site-survey-sites.txt', 'src/ui/index.html', 'notes.md.rs']:
            self.assertFalse(SCOPE.is_docs_only(['CI.md', path]), path)

    def test_empty_or_malformed_change_sets_run_everything(self):
        self.assertFalse(SCOPE.is_docs_only([]))
        self.assertFalse(SCOPE.is_docs_only(['']))
        self.assertFalse(SCOPE.is_docs_only(['docs\\x.md']))

    def test_packaged_list_matches_the_package_and_installer(self):
        package = (REPO / 'packaging' / 'windows' / 'package.ps1').read_text(encoding='utf-8')
        sources = re.search(r"\$sources=\$programs\+@\(([^)]*)\)", package)
        self.assertIsNotNone(sources)
        listed = set(re.findall(r"'([^']+)'", sources.group(1)))
        self.assertEqual({n for n in listed if n.lower().endswith('.md')}, set(SCOPE.PACKAGED_DOCS))
        installer = (REPO / 'packaging' / 'windows' / 'installer.iss').read_text(encoding='utf-8')
        shipped = set(re.findall(r'Source: "\{#PayloadRoot\}\\([^"]+\.md)"', installer))
        self.assertEqual(shipped, set(SCOPE.PACKAGED_DOCS))
        check = (REPO / 'tests' / 'windows_package.ps1').read_text(encoding='utf-8')
        expected = re.search(r"\$expected=@\(([^)]*)\)", check)
        self.assertEqual({n for n in re.findall(r"'([^']+)'", expected.group(1))
                          if n.endswith('.md')}, set(SCOPE.PACKAGED_DOCS))


BROWSER_ONLY = lambda head: '[package]\nname = "rust-browser"\n'
BROWSER_WITH_ENGINE = lambda head: '[dependencies]\nown-engine = { path = "engine" }\n'


class EngineTests(unittest.TestCase):
    def test_engine_files_skip_platform_jobs_while_the_browser_does_not_use_them(self):
        for paths in (['engine/src/lib.rs'], ['engine/Cargo.toml', 'engine/tests/pictures/start.png'],
                      ['engine/src/lib.rs', 'docs/adr/0008-x.md'],
                      ['engine/tests/wpt-layout/must-pass.txt', 'engine/layout-tests/src/main.rs']):
            self.assertTrue(SCOPE.is_engine_or_docs_only(paths, False), paths)

    def test_engine_files_run_everything_once_the_browser_uses_the_engine(self):
        self.assertFalse(SCOPE.is_engine_or_docs_only(['engine/src/lib.rs'], True))
        self.assertTrue(SCOPE.is_engine_or_docs_only(['CI.md'], True))

    def test_engine_files_with_anything_else_run_everything(self):
        for other in ['Cargo.lock', 'Cargo.toml', 'src/app.rs', '.github/workflows/ci.yml', 'README.md']:
            self.assertFalse(SCOPE.is_engine_or_docs_only(['engine/src/lib.rs', other], False), other)

    def test_the_page_program_and_page_bridge_run_everything(self):
        # The browser builds page-bridge and runs the page program in its tests; both
        # programs are packaged.
        for path in ['page/src/main.rs', 'page-bridge/src/host.rs', 'web-address/src/lib.rs',
                     'request-rules/src/lib.rs', 'fetching/src/lib.rs', 'network/src/lib.rs']:
            self.assertFalse(SCOPE.is_engine_or_docs_only([path], False), path)
            self.assertFalse(SCOPE.is_engine_or_docs_only(['engine/src/lib.rs', path], False), path)

    def test_the_test_pages_and_fonts_the_browser_builds_in_run_everything(self):
        for path in ['engine/pages/start.html', 'engine/pages/rules.css', 'engine/fonts/LICENSE',
                     'engine/fonts/LiberationSans-Regular.ttf']:
            self.assertFalse(SCOPE.is_engine_or_docs_only([path], False), path)
            self.assertFalse(SCOPE.is_engine_or_docs_only(['engine/src/lib.rs', path], False), path)

    def test_lookalike_folders_are_not_the_engine(self):
        for path in ['engines/x.rs', 'src/engine/x.rs', 'src/engine.rs', 'engine', 'engine\\x.rs']:
            self.assertFalse(SCOPE.is_engine_or_docs_only([path], False), path)

    def test_the_browser_uses_the_engine_only_through_a_path_dependency(self):
        self.assertTrue(SCOPE.browser_uses_engine(BROWSER_WITH_ENGINE('')))
        self.assertTrue(SCOPE.browser_uses_engine("x = { version = '0.1', path = './engine/' }"))
        self.assertFalse(SCOPE.browser_uses_engine(BROWSER_ONLY('')))
        self.assertFalse(SCOPE.browser_uses_engine('[workspace]\nmembers = ["engine"]\n'))
        self.assertFalse(SCOPE.browser_uses_engine((REPO / 'Cargo.toml').read_text(encoding='utf-8')))

    def test_an_unreadable_manifest_runs_everything(self):
        def broken(head):
            raise subprocess.CalledProcessError(128, 'git')
        engine = lambda base, head: ['engine/src/lib.rs']
        self.assertTrue(SCOPE.full_run_needed('pull_request', A, B, engine, broken))
        self.assertFalse(SCOPE.full_run_needed('pull_request', A, B, engine, BROWSER_ONLY))
        self.assertTrue(SCOPE.full_run_needed('pull_request', A, B, engine, BROWSER_WITH_ENGINE))


class EngineJobTests(unittest.TestCase):
    def test_engine_and_build_files_run_the_engine_jobs(self):
        for path in ['engine/src/lib.rs', 'engine/tests/pictures/first@1x.png', 'engine/Cargo.toml',
                     'engine/tests/wpt-layout/commit.txt', 'engine/tests/wpt-layout/must-pass.txt',
                     'engine/layout-tests/src/main.rs', 'engine/layout-tests/Cargo.toml',
                     'page/src/lib.rs', 'page/tests/page_process.rs', 'page-bridge/src/windows.rs',
                     'page-bridge/Cargo.toml', 'web-address/src/lib.rs', 'request-rules/src/public.rs',
                     'fetching/src/connect.rs', 'fetching/tests/crashes/answer/two-lengths',
                     'network/src/main.rs', 'network/tests/processes.rs',
                     'Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml', '.cargo/config.toml',
                     '.github/workflows/ci.yml', '.github/scripts/ci_scope.py',
                     '.github/actions/saved-pages/action.yml']:
            self.assertTrue(SCOPE.touches_engine(['CI.md', path]), path)

    def test_browser_files_and_documentation_skip_the_engine_jobs(self):
        self.assertFalse(SCOPE.touches_engine(['src/app.rs', 'README.md', 'GLOSSARY.md',
                                               '.github/workflows/security.yml', 'src/engine.rs']))

    def test_doubt_runs_the_engine_jobs(self):
        browser = lambda base, head: ['src/app.rs']
        self.assertFalse(SCOPE.engine_run_needed('pull_request', A, B, browser))
        for event in ['workflow_dispatch', 'schedule', '']:
            self.assertTrue(SCOPE.engine_run_needed(event, A, B, browser), event)
        self.assertTrue(SCOPE.engine_run_needed('push', '0' * 40, B, browser))
        self.assertTrue(SCOPE.touches_engine([]))
        def broken(base, head):
            raise subprocess.CalledProcessError(128, 'git')
        self.assertTrue(SCOPE.engine_run_needed('pull_request', A, B, broken))

    def test_engine_verdict_requires_the_jobs_only_when_needed(self):
        self.assertTrue(SCOPE.engine_verdict('true', 'success', 'success'))
        self.assertTrue(SCOPE.engine_verdict('false', 'skipped', 'skipped'))
        for case in [('true', 'success', 'failure'), ('true', 'skipped', 'skipped'),
                     ('true', 'cancelled', 'success'), ('false', 'success', 'skipped'),
                     ('', 'skipped', 'skipped'), ('yes', 'success', 'success')]:
            self.assertFalse(SCOPE.engine_verdict(*case), case)
        self.assertEqual(SCOPE.main(['ci_scope.py', 'engine-result', 'true', 'success', 'success']), 0)
        self.assertEqual(SCOPE.main(['ci_scope.py', 'engine-result', 'true', 'success', 'failure']), 1)


class AuditTests(unittest.TestCase):
    def test_dependency_and_audit_files_need_the_audit(self):
        for path in ['Cargo.lock', 'Cargo.toml', 'engine/Cargo.toml', 'engine/fuzz/Cargo.lock',
                     '.cargo/audit.toml', '.cargo/config.toml', 'rust-toolchain.toml',
                     '.github/workflows/security.yml', '.github/scripts/ci_scope.py',
                     'supply-chain/audits.toml', 'docs/library-records.md',
                     '.github/scripts/library_records.py']:
            self.assertTrue(SCOPE.touches_dependencies(['CI.md', path]), path)

    def test_code_and_documentation_alone_skip_the_audit(self):
        self.assertFalse(SCOPE.touches_dependencies(['src/app.rs', 'engine/src/lib.rs', 'GLOSSARY.md',
                                                     '.github/workflows/ci.yml', 'notCargo.toml.md']))

    def test_empty_or_malformed_change_sets_need_the_audit(self):
        self.assertTrue(SCOPE.touches_dependencies([]))
        self.assertTrue(SCOPE.touches_dependencies(['']))
        self.assertTrue(SCOPE.touches_dependencies(['x\\Cargo.lock']))

    def test_only_pull_requests_can_skip_the_audit(self):
        code = lambda base, head: ['src/app.rs']
        self.assertFalse(SCOPE.audit_needed('pull_request', A, B, code))
        for event in ['push', 'schedule', 'workflow_dispatch', '']:
            self.assertTrue(SCOPE.audit_needed(event, A, B, code), event)

    def test_doubt_audits(self):
        code = lambda base, head: ['src/app.rs']
        for base in ['', '0' * 40, 'abc']:
            self.assertTrue(SCOPE.audit_needed('pull_request', base, B, code), base)
        def broken(base, head):
            raise subprocess.CalledProcessError(128, 'git')
        self.assertTrue(SCOPE.audit_needed('pull_request', A, B, broken))


class DecisionTests(unittest.TestCase):
    def test_only_pull_requests_and_pushes_are_diffed(self):
        docs = lambda base, head: ['CI.md']
        self.assertFalse(SCOPE.full_run_needed('pull_request', A, B, docs, BROWSER_ONLY))
        self.assertFalse(SCOPE.full_run_needed('push', A, B, docs, BROWSER_ONLY))
        for event in ['workflow_dispatch', 'schedule', 'merge_group', '']:
            self.assertTrue(SCOPE.full_run_needed(event, A, B, docs, BROWSER_ONLY), event)

    def test_unusable_commits_run_everything(self):
        docs = lambda base, head: ['CI.md']
        for base in ['', '0' * 40, 'abc', 'g' * 40, A + 'a']:
            self.assertTrue(SCOPE.full_run_needed('push', base, B, docs, BROWSER_ONLY), base)
            self.assertTrue(SCOPE.full_run_needed('push', A, base, docs, BROWSER_ONLY), base)

    def test_a_failed_diff_runs_everything(self):
        def broken(base, head):
            raise subprocess.CalledProcessError(128, 'git')
        self.assertTrue(SCOPE.full_run_needed('pull_request', A, B, broken, BROWSER_ONLY))

    def test_verdict_requires_every_needed_job(self):
        self.assertTrue(SCOPE.verdict('success', 'true', 'success', 'success'))
        self.assertTrue(SCOPE.verdict('success', 'false', 'skipped', 'skipped'))
        for case in [('success', 'true', 'skipped', 'skipped'),
                     ('success', 'true', 'success', 'failure'),
                     ('success', 'true', 'cancelled', 'success'),
                     ('success', 'false', 'success', 'skipped'),
                     ('success', 'false', 'failure', 'skipped'),
                     ('failure', 'false', 'skipped', 'skipped'),
                     ('skipped', 'true', 'success', 'success'),
                     ('success', '', 'success', 'success'),
                     ('success', 'yes', 'skipped', 'skipped')]:
            self.assertFalse(SCOPE.verdict(*case), case)

    def test_verdict_requires_the_linux_job_when_given(self):
        self.assertTrue(SCOPE.verdict('success', 'true', 'success', 'success', 'success'))
        self.assertTrue(SCOPE.verdict('success', 'false', 'skipped', 'skipped', 'skipped'))
        for case in [('success', 'true', 'success', 'success', 'failure'),
                     ('success', 'true', 'success', 'success', 'skipped'),
                     ('success', 'true', 'success', 'success', 'cancelled'),
                     ('success', 'false', 'skipped', 'skipped', 'success')]:
            self.assertFalse(SCOPE.verdict(*case), case)

    def test_verdict_requires_the_arch_package_job_when_given(self):
        self.assertTrue(SCOPE.verdict('success', 'true', *['success'] * 4))
        self.assertTrue(SCOPE.verdict('success', 'false', *['skipped'] * 4))
        for arch in ('failure', 'skipped', 'cancelled'):
            case = ('success', 'true', 'success', 'success', 'success', arch)
            self.assertFalse(SCOPE.verdict(*case), case)
        self.assertFalse(SCOPE.verdict('success', 'false', 'skipped', 'skipped', 'skipped', 'success'))

    def test_result_command_reports_and_judges_every_job(self):
        self.assertEqual(SCOPE.main(['ci_scope.py', 'result', 'success', 'true', *['success'] * 4]), 0)
        self.assertEqual(SCOPE.main(['ci_scope.py', 'result', 'success', 'true', 'success', 'success', 'success', 'failure']), 1)
        self.assertEqual(SCOPE.main(['ci_scope.py', 'result', 'success', 'true', *['success'] * 5]), 2)


@unittest.skipUnless(shutil.which('git'), 'git is required')
class GitDiffTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.root, ignore_errors=True)
        self.git('init', '-q', '-b', 'main')
        self.git('config', 'user.email', 'ci@example.invalid')
        self.git('config', 'user.name', 'ci')
        self.write('src/x.rs', 'fn main() {}\n')
        self.write('CI.md', 'notes\n')
        self.write('Cargo.toml', '[package]\nname = "x"\n')
        self.base = self.commit('base')

    def git(self, *args):
        return subprocess.run(['git', '-C', str(self.root), *args], check=True,
                              capture_output=True).stdout.decode().strip()

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding='utf-8')

    def commit(self, message):
        self.git('add', '-A')
        self.git('commit', '-q', '-m', message)
        return self.git('rev-parse', 'HEAD')

    def run_git(self, args, **kw):
        return subprocess.run(['git', '-C', str(self.root), *args[1:]], **kw)

    def decide(self, head):
        return SCOPE.full_run_needed('pull_request', self.base, head,
                                     lambda b, h: SCOPE.changed_paths(b, h, self.run_git),
                                     lambda h: SCOPE.manifest_at(h, self.run_git))

    def audit(self, head):
        return SCOPE.audit_needed('pull_request', self.base, head,
                                  lambda b, h: SCOPE.changed_paths(b, h, self.run_git))

    def test_engine_commits_skip_until_the_browser_depends_on_the_engine(self):
        self.write('engine/src/lib.rs', 'pub fn draw() {}\n')
        self.assertFalse(self.decide(self.commit('engine')))
        self.write('Cargo.toml', '[package]\nname = "x"\n[dependencies]\nown-engine = { path = "engine" }\n')
        self.commit('browser uses the engine')
        self.base = self.git('rev-parse', 'HEAD')
        self.write('engine/src/lib.rs', 'pub fn draw() { }\n')
        self.assertTrue(self.decide(self.commit('engine again')))

    def test_audit_runs_only_for_dependency_changes(self):
        self.write('src/x.rs', 'fn main() { }\n')
        self.assertFalse(self.audit(self.commit('code')))
        self.write('Cargo.lock', '# lock\n')
        self.assertTrue(self.audit(self.commit('lock')))

    def test_docs_commit_is_skipped_and_code_commit_is_not(self):
        self.write('CI.md', 'more notes\n')
        self.assertFalse(self.decide(self.commit('docs')))
        self.write('src/x.rs', 'fn main() { }\n')
        self.assertTrue(self.decide(self.commit('code')))

    def test_whole_pull_request_is_classified_not_only_the_last_push(self):
        self.write('src/x.rs', 'fn main() { }\n')
        self.commit('code')
        self.write('CI.md', 'more notes\n')
        self.assertTrue(self.decide(self.commit('docs on top of code')))

    def test_renaming_code_to_markdown_is_not_docs_only(self):
        self.git('mv', 'src/x.rs', 'src/x.md')
        self.assertTrue(self.decide(self.commit('rename')))

    def test_unknown_commit_runs_everything(self):
        self.assertTrue(self.decide('c' * 40))


if __name__ == '__main__':
    unittest.main()
