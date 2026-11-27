"""Feature suites use Cargo's feature resolution and exact Nextest binaries."""
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest import mock

GATE = runpy.run_path(str(Path(__file__).resolve().parents[1] / 'gate'), run_name='gate')


class FeatureTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.path = self.root / 'tools/lib/feature_tests.txt'
        self.path.parent.mkdir(parents=True)
        self.path.write_text('# Feature, binary ID and reason.\n')
        self.metadata = {
            'workspace_members': ['vm', 'gui'],
            'packages': [
                dict(id='vm', name='romacs-vm', features={'owner-heaps': []}),
                dict(id='gui', name='romacs-vm-gui', features={'example': []}),
                dict(id='dep', name='dependency', features={'example': []}),
            ],
        }

    def plan(self, *rows):
        with self.path.open('a') as file:
            file.writelines(row + '\n' for row in rows)
        entries = GATE['feature_tests'](self.root)
        return GATE['feature_plan'](entries, self.metadata)

    def test_comments_and_whitespace_and_multiple_binaries(self):
        self.assertEqual(self.plan(
            ' romacs-vm/owner-heaps romacs-vm::l1_substrate # substrate',
            '',
            'romacs-vm/owner-heaps\tromacs-vm::l1_layout  # layout'),
            {'romacs-vm/owner-heaps': ('romacs-vm::l1_layout', 'romacs-vm::l1_substrate')})

    def test_malformed_line_reports_the_list(self):
        with self.assertRaisesRegex(ValueError, r'feature_tests\.txt:2:'):
            self.plan('romacs-vm/owner-heaps romacs-vm::l1_substrate')

    def test_missing_feature_fails_before_feature_commands(self):
        for feature, binary in [('romacs-vm/l1', 'romacs-vm::substrate'),
                                ('dependency/example', 'dependency')]:
            with self.subTest(feature=feature):
                self.path.write_text('')
                with self.assertRaisesRegex(ValueError, f'workspace does not declare {feature}'):
                    self.plan(f'{feature} {binary} # feature test')

    def test_empty_list_starts_no_commands_or_suites(self):
        plan, suites = self.plan(), {}
        with mock.patch('subprocess.Popen') as process:
            self.assertEqual(GATE['run_feature_suites'](self.root, self.root, self.root,
                                                       plan, {}, suites, 1, 0), [])
        process.assert_not_called()
        self.assertEqual(suites, {})
        self.assertFalse((self.root / 'nextest.toml').exists())

    def test_changed_selects_packages_and_test_files_without_structural_tests(self):
        plan = {'everything': False, 'packages': {'whole': 'source change'},
                'files': {'single::foo': 'test change'}, 'packages_to_build': ['whole', 'single', 'structural']}
        self.assertEqual(GATE['changed_feature_packages'](plan), ['single', 'whole'])
        self.assertIsNone(GATE['changed_feature_packages']({**plan, 'everything': True}))

    def test_focused_selects_packages_with_matching_runnable_tests(self):
        def binary(package, status, ignored=False):
            return {'package-name': package,
                    'testcases': {'test': {'ignored': ignored, 'filter-match': {'status': status}}}}
        self.assertEqual(GATE['selected_packages']([{
            'matches': binary('runs', 'matches'),
            'ignored': binary('ignored', 'matches', ignored=True),
            'mismatch': binary('different', 'mismatch'),
        }]), {'runs'})

    def test_unenabled_test_target_is_not_requested_explicitly_by_default(self):
        metadata = {'packages': [dict(id='pkg', name='pkg', targets=[
            dict(name='ordinary', kind=['test']),
            {'name': 'feature_test', 'kind': ['test'], 'required-features': ['opt-in']},
        ])]}
        self.assertEqual(GATE['test_targets'](metadata, {'pkg'}, {('pkg', 'folded')}),
                         ['--lib', '--bins', '--test', 'ordinary'])
        metadata['resolve'] = {'nodes': [dict(id='pkg', features=['opt-in'])]}
        self.assertEqual(GATE['test_targets'](metadata, {'pkg'}, {('pkg', 'folded')}),
                         ['--lib', '--bins', '--test', 'feature_test', '--test', 'ordinary'])

    def test_one_feature_checks_the_workspace_and_runs_only_its_binaries(self):
        commands = GATE['feature_commands'](
            'romacs-vm/owner-heaps', ('romacs-vm', 'romacs-vm::l1_substrate'),
            ['--locked', '--offline'], ['cargo', 'nextest'], 3, 2)
        check, listing, run = commands
        self.assertEqual(check, ['cargo', 'check', '--workspace', '--all-targets',
                                 '--profile', 'gate', '--locked', '--offline',
                                 '--features', 'romacs-vm/owner-heaps'])
        for command in listing, run:
            self.assertIn('--lib', command)
            self.assertEqual(command[command.index('--test') + 1], 'l1_substrate')
            self.assertEqual(command[command.index('--features') + 1], 'romacs-vm/owner-heaps')
            self.assertEqual(command[command.index('-E') + 1],
                             'binary_id(=romacs-vm) | binary_id(=romacs-vm::l1_substrate)')
        self.assertEqual(run[run.index('--test-threads') + 1], '3')
        self.assertEqual(run[run.index('--retries') + 1], '0')
        self.assertEqual(run[run.index('--stress-count') + 1], '2')

    def test_two_features_have_independent_checks_and_runs(self):
        plan = self.plan('romacs-vm/owner-heaps romacs-vm::l1_layout # layout',
                         'romacs-vm-gui/example romacs-vm-gui::sample # example')
        commands = [GATE['feature_commands'](feature, binaries, [], ['cargo', 'nextest'], 1, 1)
                    for feature, binaries in plan.items()]
        self.assertEqual([(check[-1], run[run.index('-E') + 1])
                          for check, _, run in commands],
                         [('romacs-vm-gui/example', 'binary_id(=romacs-vm-gui::sample)'),
                          ('romacs-vm/owner-heaps', 'binary_id(=romacs-vm::l1_layout)')])


if __name__ == '__main__':
    unittest.main()
