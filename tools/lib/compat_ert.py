"""The ERT half of the compatibility bar (`tools/compat`): which suites make
each unit, running every suite file once, and each test's outcome.

A unit is a check module (`make check-list`, read from the tree under test),
an external package a units file names, or one of GNU's suites for the
interface.  A suite file runs once, however many units name it; a unit's
tests are its files' tests.  Suites run through the tree's own
`tools/test-ert`, on the binary under test (`--batch`), each file in its own
process and private HOME.
"""
import argparse
import importlib.machinery
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

PREFIX = 'ERT-SCOREBOARD '
# GNU's suites for the familiar interface (ROOT-REDESIGN-METHOD A2), by path
# under test/gnu/test.  A name the pin lacks is reported, not dropped.
INTERFACE = ('lisp/simple-tests.el', 'lisp/minibuffer-tests.el', 'src/keymap-tests.el',
             'lisp/kmacro-tests.el', 'src/window-tests.el', 'lisp/help-fns-tests.el',
             'lisp/cus-edit-tests.el', 'lisp/isearch-tests.el', 'lisp/register-tests.el')


def test_ert(tree):
    """The tree's `tools/test-ert', loaded as a module: its ROOT is TREE."""
    path = tree / 'tools/test-ert'
    loader = importlib.machinery.SourceFileLoader('compat_test_ert', str(path))
    module = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
    loader.exec_module(module)
    return module


def modules(ert):
    """Each check module of the tree, with its suite files."""
    bases = ert.directories(ert.ROOT)
    names = {d.name for d in ert.packages(bases)}
    names |= {name for name in ert.bundled_names(bases) if ert.module_suites(name, bases)}
    return {name: ert.module_suites(name, bases) for name in sorted(names)}


def gnu_copy(tree, relative, scratch):
    """GNU's suite RELATIVE (under test/gnu/test) copied, with its resources
    directory, into SCRATCH, since GNU's tests write beside themselves: the
    copy's path, or None when the pin has no such file."""
    source = tree / 'test/gnu/test' / relative
    if not source.is_file():
        return None
    target = scratch / relative
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy(source, target)
    resources = source.with_name(source.stem.removesuffix('-tests') + '-resources')
    if resources.is_dir() and not (target.parent / resources.name).exists():
        shutil.copytree(resources, target.parent / resources.name)
    return target


def ident(path, tree, scratch):
    """A suite file's name that two runs share: its path in the tree, GNU's
    path for a scratch copy, else the path as given."""
    path = Path(path)
    if path.is_relative_to(scratch / 'gnu'):
        return 'test/gnu/test/' + str(path.relative_to(scratch / 'gnu'))
    if path.is_relative_to(tree):
        return str(path.relative_to(tree))
    return str(path)


def plan(tree, external, scratch):
    """The run: UNITS (name -> {part, files, load, require, why}) and GROUPS
    (extra load-path directories -> files), each file once.  EXTERNAL is the
    units file's mapping (see `tools/compat --help')."""
    ert = test_ert(tree)
    units, groups = {}, {(): set()}
    for name, files in modules(ert).items():
        units[name] = dict(part='packages', kind='module', files=[str(f) for f in files])
        groups[()].update(files)
    for relative in INTERFACE:
        copy = gnu_copy(tree, relative, scratch / 'gnu')
        units['gnu:' + relative] = dict(part='interface', kind='gnu-suite', files=[str(copy)] if copy else [],
                                        why=None if copy else f'test/gnu/test/{relative} is not in the GNU pin')
        if copy:
            groups[()].add(copy)
    for name, spec in external.items():
        unit = dict(part='packages', kind='external', files=[], load=spec.get('load', []),
                    require=spec.get('require'))
        for relative in spec.get('gnu', []):
            copy = gnu_copy(tree, relative, scratch / 'gnu')
            if copy:
                unit['files'].append(str(copy))
                groups[()].add(copy)
            else:
                unit.setdefault('missing', []).append(f'test/gnu/test/{relative} is not in the GNU pin')
        if spec.get('tests'):
            key = tuple(spec.get('load', []))
            files = [Path(p) for p in spec['tests']]
            unit['files'] += [str(p) for p in files]
            groups.setdefault(key, set()).update(files)
        if name in units:
            units[name]['files'] = sorted(set(units[name]['files']) | set(unit['files']))
            units[name].update(kind='module+external', require=unit['require'], load=unit['load'])
        else:
            units[name] = unit
    return ert, units, {k: sorted(v) for k, v in groups.items() if v}


def outcomes(output):
    """Each test's outcome in a file's ERT-SCOREBOARD protocol: passed,
    failed, skipped or quit; a selected test with no result is `missing'."""
    selected, results = [], {}
    for line in output.split('\n'):
        if not line.startswith(PREFIX):
            continue
        try:
            row = json.loads(line[len(PREFIX):])
        except ValueError:
            continue
        if not isinstance(row, dict):
            continue
        if row.get('event') == 'selected' and isinstance(row.get('names'), list):
            selected = row['names']
        elif row.get('event') == 'result' and isinstance(row.get('test'), str):
            results[row['test']] = row.get('outcome')
    return {name: results.get(name, 'missing') for name in selected} | results


def hosted(binary):
    """The Lisp directory installed beside BINARY (an installed build's
    share/romacs/lisp), or None for a build tree's binary."""
    for candidate in (binary.parent / 'lisp', binary.parent.parent / 'share/romacs/lisp'):
        if candidate.is_dir():
            return candidate
    return None


def wait_gnu_binary(log):
    """Wait while another GNU test binary runs (one at a time, lane-wide)."""
    while subprocess.run(['pgrep', '-f', 'romacs-gnu-ert'], capture_output=True).returncode == 0:
        log('another romacs-gnu-ert runs; waiting 30 s')
        time.sleep(30)


def run(binary, tree, external, out, jobs, timeout, store, log, only=None):
    """Run every unit's suites once on BINARY (the units ONLY names, when
    given); return the record."""
    scratch = out / 'ert-scratch'
    scratch.mkdir(parents=True, exist_ok=True)
    ert, units, groups = plan(tree, external, scratch)
    if only:
        units = {name: unit for name, unit in units.items() if name in only}
        wanted = {f for unit in units.values() for f in unit['files']}
        groups = {k: [f for f in v if str(f) in wanted] for k, v in groups.items()}
        groups = {k: v for k, v in groups.items() if v}
    lisp = hosted(binary)
    if lisp:
        os.environ['ROMACS_LISP_DIR'] = str(lisp)
    wait_gnu_binary(log)
    args = argparse.Namespace(selector=ert.SELECTOR_DEFAULT, timeout=timeout, jobs=jobs, logs=None,
                              store=store, compiled=False)
    bases = ert.directories(ert.ROOT)
    files, started = {}, time.monotonic()
    for extra, paths in groups.items():
        log(f'ERT: {len(paths)} files, load-path +{list(extra)}')
        load = bases + [Path(p) for p in extra]
        for result in ert.run_files(args, [Path(p) for p in paths], binary, load, lambda: None):
            files[ident(result['path'], tree, scratch)] = dict(status=result['status'], reason=result['reason'],
                                              elapsed=round(result['elapsed'], 2),
                                              tests=outcomes(result['output']))
            (out / 'ert-logs').mkdir(exist_ok=True)
            name = str(result['path']).replace('/', '_')[-180:] + '.log'
            (out / 'ert-logs' / name).write_text(result['output'], encoding='utf-8')
    for unit in units.values():
        unit['files'] = sorted(ident(f, tree, scratch) for f in unit['files'])
    loads = {name: load_check(binary, unit, ert, args, out) for name, unit in units.items()
             if unit.get('require') and not unit['files']}
    record = dict(tree=str(tree), lisp=str(lisp) if lisp else None, jobs=jobs, timeout=timeout,
                  selector=ert.SELECTOR_DEFAULT, seconds=round(time.monotonic() - started, 1),
                  units=units, files=files, loads=loads)
    return record


def load_check(binary, unit, ert, args, out):
    """A package with no ERT: whether `(require FEATURE)' succeeds in batch,
    on its load-path, in a private HOME."""
    import tempfile
    with tempfile.TemporaryDirectory(prefix='compat-load-') as temp, ert.runtime_directory() as runtime:
        home = Path(temp)
        env = ert.host_environment(home, runtime, binary, None)
        command = [str(binary), '-Q', '--batch']
        for directory in unit.get('load', []):
            command += ['-L', directory]
        form = f"(progn (require '{unit['require']}) (princ \"COMPAT-LOADED\\n\"))"
        status = ert.run_host(command + ['--eval', form], env, home, home / 'output', 300, lambda: None)
        output = (home / 'output').read_text(errors='replace')
    return dict(loaded=status == 0 and 'COMPAT-LOADED' in output, status=status, tail=output[-400:])
