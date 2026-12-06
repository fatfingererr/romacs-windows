"""Pinned fixtures, C grammar detection, Romacs staging/reuse, and batch world preparation."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import traceback

import common


def fixtures(cache, gnu_source):
    """The fixture directory: the Emacs tree at PIN and the 5,000 files,
    made once and checked every run."""
    root = cache / 'fixtures'
    root.mkdir(parents=True, exist_ok=True)
    tree = root / common.TREE
    if not tree.exists():
        staging = Path(tempfile.mkdtemp(prefix='tree-', dir=root))
        common.git('clone', '-q', '--shared', '--no-checkout', gnu_source, str(staging / 'tree'))
        common.git('-c', 'advice.detachedHead=false', 'checkout', '-q', common.PIN, cwd=staging / 'tree')
        (staging / 'tree').rename(tree)
        staging.rmdir()
    if common.git('rev-parse', 'HEAD', cwd=tree).strip() != common.PIN:
        raise SystemExit(f'{tree} is not at {common.PIN}')
    if common.git('--no-optional-locks', 'status', '--porcelain', cwd=tree).strip():
        raise SystemExit(f'{tree} has changes; a workload wrote there (git -C {tree} status)')
    for name, digest in common.PINNED.items():
        if hashlib.sha256((tree / name).read_bytes()).hexdigest() != digest:
            raise SystemExit(f'{tree / name} does not match its pinned SHA-256')
    files = root / 'd5000'
    if not files.exists():
        staging = Path(tempfile.mkdtemp(prefix='d5000-', dir=root))
        for n in range(common.DIR_FILES):
            path = staging / f'file-{n:04}.txt'
            path.write_text('x\n')
            os.utime(path, (common.DIR_MTIME, common.DIR_MTIME))
        staging.rename(files)
    digest = common.directory_manifest(files)
    if digest != common.EXPECTED_D5000:
        raise SystemExit(f'{files} is not the 5,000-file fixture (manifest {digest})')
    return root, {'tree': str(tree), 'commit': common.PIN, 'pinned': common.PINNED, 'd5000_manifest': digest}


def verify_headline_package(path, commit):
    if (common.git('rev-parse', 'HEAD', cwd=path).strip() != commit
            or common.git('--no-optional-locks', 'status', '--porcelain', '--ignored=matching', cwd=path).strip()):
        raise common.Refused(f'{path} does not match its pinned checkout at {commit}')
    return path


def headline_package(work, name, upstream, commit):
    """Use a provisioned checkout or check out the pin from a local mirror."""
    override = os.environ.get(f'ROMACS_PERFBENCH_{name.upper().replace("-", "_")}_SOURCE')
    cached = Path(os.environ['ROMACS_GNU_SOURCE']).expanduser().absolute().parent / 'perfbench-packages' / name
    if not override and cached.exists():
        return verify_headline_package(cached, commit)
    source = Path(override).expanduser() if override else Path.home() / 'Projects/emacs-lisp' / name
    if not source.is_dir():
        raise common.Refused(f'provision {upstream} at {commit} in {cached}, or supply a local Git mirror (missing {source})')
    path = work / name
    common.git('clone', '-q', '--shared', '--no-checkout', str(source.absolute()), str(path), timeout=45)
    common.git('checkout', '--detach', '-q', commit, cwd=path)
    return verify_headline_package(path, commit)


def prepare_headline(ctx, pins, wanted):
    ctx.headline, details = common.headline.fixtures(ctx.fixtures / common.TREE, ctx.work)
    pins['headline'] = details
    if not any(case.name in wanted and case.operation.startswith('stream') for case in common.headline.ROWS):
        return
    packages, errors, identities = [], [], {}
    for name, (upstream, commit) in common.headline.PACKAGES.items():
        identity = identities[name] = {'commit': commit, 'upstream': upstream}
        try:
            packages.append(headline_package(ctx.work, name, upstream, commit))
            identity['verified'] = True
        except common.SESSION_FAILURES as error:
            stderr = getattr(error, 'stderr', '') or ''
            if isinstance(stderr, bytes):
                stderr = stderr.decode(errors='replace')
            ctx.log(f'headline {name} pin', traceback.format_exc() + stderr)
            identity['verified'] = False
            errors.append(f'{name}: could not check out pin {commit}: {error}')
    if errors:
        ctx.headline['packages_error'] = '; '.join(errors)
    ctx.headline['packages'] = packages
    details['agent_packages'] = identities


def compile_report(code, stdout, stderr):
    """The report `--compile-lisp-tree' ended with CODE, its last line of
    STDOUT; or the end of its STDERR, the run's failure."""
    last = (stdout.strip().splitlines() or [''])[-1]
    try:
        report = json.loads(last) if code in (0, 2) else None
    except json.JSONDecodeError:
        report = None
    if not isinstance(report, dict):
        raise SystemExit(f'--compile-lisp-tree failed ({code}), with no report:\n{stderr[-4000:]}')
    return report


def _build_json(binary):
    """Read build.json beside BINARY or at its installation root, or None."""
    for candidate in (binary.parent / 'build.json', binary.parent.parent / 'build.json'):
        if candidate.is_file():
            try:
                return json.loads(candidate.read_text())
            except (OSError, json.JSONDecodeError):
                return None
    return None


def _reusable_compile_summary(binary, store):
    """Summary metadata for a reused compiled store beside BINARY."""
    for candidate in (binary.parent / 'compile-lisp.json', binary.parent.parent / 'compile-lisp.json'):
        if candidate.is_file():
            try:
                data = json.loads(candidate.read_text())
                if isinstance(data, dict) and 'files' in data:
                    return {**data, 'reused': True}
            except (OSError, json.JSONDecodeError):
                pass
    compiled = sum(1 for _ in store.glob('*/*/*.rlc'))
    return {'files': compiled, 'not_compiled': 0, 'seconds': 0.0, 'reused': True}


def _recorded_lisp_dir(build):
    """Return the recorded lisp directory from build.json's world_build recipe, or None."""
    for entry in build.get('world_build') or ():
        for line in entry.get('recipe') or ():
            if isinstance(line, str) and line.startswith('lisp '):
                return Path(line[5:]).resolve()
    return None


def _runtime_matches_install(binary, runtime, build):
    """Whether RUNTIME matches BINARY's recorded installation provenance."""
    recorded_lisp = _recorded_lisp_dir(build)
    if recorded_lisp is not None:
        return (runtime / 'lisp').resolve() == recorded_lisp
    expected = (binary.parent.parent / 'share/romacs', binary.parent)
    return any(candidate.is_dir() and runtime == candidate.resolve() for candidate in expected)


def _stale_lisp_source(runtime, store):
    """Return the first runtime/lisp source newer than the compiled STORE, or None."""
    rlc_files = list(store.glob('*/*/*.rlc'))
    if not rlc_files:
        return 'compiled store has no .rlc artifacts'
    store_cutoff = min(path.stat().st_mtime for path in rlc_files)
    lisp_dir = (runtime / 'lisp').resolve()
    el_files = sorted(lisp_dir.rglob('*.el'))
    if not el_files:
        return 'runtime/lisp has no .el sources'
    for src in el_files:
        if src.stat().st_mtime > store_cutoff:
            return f'runtime/lisp/{src.relative_to(lisp_dir)} is newer than compiled store'
    bundled = lisp_dir / 'bundled.json'
    if bundled.is_file() and bundled.stat().st_mtime > store_cutoff:
        return 'runtime/lisp/bundled.json is newer than compiled store'
    return None


def verify_reusable_runtime(binary, runtime):
    """Verify whether BINARY + RUNTIME can safely reuse BINARY's compiled `.lisp'
    store without staging.  Fails closed: returns ((binary, runtime, store, meta), None)
    only when build.json provenance, binary SHA-256, runtime match, and store
    freshness all pass; otherwise returns (None, reason)."""
    binary = Path(binary).resolve()
    runtime = Path(runtime).resolve()
    store = binary.with_name(f'{binary.name}.lisp')
    if not store.is_dir():
        return None, f'missing compiled store {store}'
    if missing := [t for t in common.INSTALL_TREES if not (runtime / t).resolve().is_dir()]:
        return None, f'runtime missing {", ".join(missing)}'
    build = _build_json(binary)
    if not isinstance(build, dict) or not build.get('binary_sha256'):
        return None, 'missing build.json with binary_sha256 provenance'
    actual = hashlib.sha256(binary.read_bytes()).hexdigest()
    if build['binary_sha256'] != actual:
        return None, 'binary sha256 does not match build.json'
    if not _runtime_matches_install(binary, runtime, build):
        return None, f'runtime {runtime} does not match installation of {binary}'
    if stale := _stale_lisp_source(runtime, store):
        return None, stale
    return (binary, runtime, store, _reusable_compile_summary(binary, store)), None


def try_reuse_runtime(binary, runtime):
    """Return (binary, runtime, store, install_meta) when verified reusable, else None."""
    return verify_reusable_runtime(binary, runtime)[0]


def stage_install(cache, binary, runtime):
    """BINARY as an installer leaves it, with the COMPANIONS built beside
    it, RUNTIME's trees beside it and its Lisp compiled ahead of use: (the
    staged binary, the compile's summary)."""
    trees = {tree: (runtime / tree).resolve() for tree in common.INSTALL_TREES}
    if missing := [tree for tree, source in trees.items() if not source.is_dir()]:
        raise SystemExit(f'{runtime} is no runtime tree: it has no {", ".join(missing)}')
    digest = hashlib.sha256(binary.read_bytes())
    companions = [path for name in common.COMPANIONS if (path := binary.with_name(name)).is_file()]
    for path in companions:
        digest.update(path.name.encode() + path.read_bytes())
    for tree, source in trees.items():
        for path in sorted(p for p in source.rglob('*') if p.is_file()):
            digest.update(f'{tree}/{path.relative_to(source)}'.encode() + path.read_bytes())
    parent = cache / 'install'
    root = parent / digest.hexdigest()[:16]
    staged, summary = root / 'romacs-vm-gui', root / 'compile-lisp.json'
    if summary.exists():
        return staged, json.loads(summary.read_text())
    parent.mkdir(exist_ok=True)
    for other in parent.iterdir():
        shutil.rmtree(other)
    root.mkdir()
    for tree, source in trees.items():
        (root / tree).parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(['cp', '-a', '--reflink=auto', str(source), str(root / tree)], check=True, timeout=600)
    shutil.copy2(binary, staged)
    for path in companions:
        shutil.copy2(path, root / path.name)
    home = root / 'home'
    home.mkdir()
    started = time.time()
    print(f'staging an installation in {root}, compiling its Lisp', flush=True)
    done = subprocess.run([str(staged), '--compile-lisp-tree', '--jobs', str(common.LISP_JOBS)], cwd=root, timeout=3600,
                          env={'PATH': os.environ['PATH'], 'HOME': str(home), 'LANG': 'C.UTF-8',
                               'ROMACS_RUNTIME_ROOT': str(root), 'ROMACS_LISP_DIR': str(root / 'lisp')},
                          stdin=subprocess.DEVNULL, capture_output=True, text=True)
    report = compile_report(done.returncode, done.stdout, done.stderr)
    made = {'files': report['files'], 'not_compiled': len(report['source_only']) + len(report['errors']),
            'seconds': round(time.time() - started, 1), 'store_bytes': report['store_bytes']}
    summary.write_text(json.dumps(made))
    return staged, made


def resolve_romacs_runtime(cache, binary, runtime, *, romacs_source=False, reuse_runtime=False):
    """Resolve (romacs_bin, runtime_dir, store_dir, install_meta) for a run."""
    binary = Path(binary).resolve()
    runtime = Path(runtime).resolve()
    if romacs_source:
        return binary, runtime, None, None
    if reuse_runtime:
        reused, reason = verify_reusable_runtime(binary, runtime)
        if reused is not None:
            print(f'reusing pre-compiled runtime at {reused[2]}', flush=True)
            return reused
        print(f'perfbench: --reuse-runtime refused ({reason}); staging anew', file=sys.stderr)
    staged, install = stage_install(cache, binary, runtime)
    return staged, staged.parent, staged.with_name(f'{staged.name}.lisp'), install


def boot_instructions(ctx, env):
    """The instructions of one batch boot in ENV."""
    stat = ctx.scratch('.stat')
    _, _, instructions = common.run([ctx.engines['romacs'], '-Q', '--batch', '--eval', 'nil'], env, ctx.fixtures, 300, stat)
    stat.unlink()
    return instructions


def wait_for_world(ctx, env, ceiling):
    """Return once a boot in ENV is a boot from a world, under CEILING."""
    deadline = time.time() + 600
    while time.time() < deadline:
        instructions = boot_instructions(ctx, env)
        if instructions and instructions < ceiling:
            return
        time.sleep(5)
    raise SystemExit('no batch world after 10 minutes; a run would boot from source and not say so')


def prepare_batch_world(ctx, env):
    """The batch world ENV's HOME boots from, returning the instruction ceiling
    that separates a world boot from a source boot."""
    romacs = Path(ctx.engines['romacs'])
    beside = romacs.with_name(f'{romacs.name}.worlds')
    if beside.is_dir() and any(beside.glob('*.rwi')):
        warm = boot_instructions(ctx, env)
        return warm * 2 if warm else None
    store = Path(env['XDG_CACHE_HOME']) / 'romacs/worlds'
    store.mkdir(mode=0o700, parents=True)
    store.parent.chmod(0o700)
    ceiling = boot_instructions(ctx, env) / 4
    wait_for_world(ctx, env, ceiling)
    return ceiling


def c_grammar(cache):
    """The C grammar Romacs links, built for GNU under CACHE, and its commit;
    (None, {}) where it cannot be built, and GNU loads its own."""
    try:
        return common.treesit_grammars.pinned(common.REPO, cache / 'grammars', ['c'])
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f'perfbench: no pinned C grammar for GNU ({error}); GNU loads its own', file=sys.stderr)
        return None, {}


def grammar_versions(ctx):
    """{engine: the C grammar it loads, as the rows see it}."""
    versions = {}
    for engine in ('gnu', 'romacs'):
        env = common.private_env(ctx.work, f'grammar-{engine}', ctx.engine_env[engine])
        argv = [ctx.engines[engine], '-Q', '--batch', '-l', str(common.LOADED_LISP),
                '--eval', common.treesit_grammars.PROBE.format(language='c')]
        try:
            out = subprocess.run(argv, env=env, capture_output=True, text=True, timeout=60).stdout
        except (OSError, subprocess.TimeoutExpired) as error:
            out = str(error)
        versions[engine] = common.treesit_grammars.describe(out, 'c', ctx.grammars, ctx.grammar_commits.get('c'))
    return versions


def runtime_of(args):
    """The runtime tree: --runtime, else the one the binary finds itself."""
    binary = Path(args.romacs).resolve()
    for candidate in (args.runtime, os.environ.get('ROMACS_RUNTIME_ROOT'), binary.parent.parent / 'share/romacs',
                      binary.parent):
        if candidate and (Path(candidate) / 'lisp/bundled.json').is_file():
            return Path(candidate).resolve()
    raise SystemExit('no runtime: give --runtime DIR (holding lisp/ with its bundled.json)')


def commit_of(args):
    """--commit, else the build.json beside the binary, or at the root of
    its installation (beside its bin/), where an install writes it."""
    if args.commit:
        return args.commit
    binary = Path(args.romacs).resolve()
    for build in (binary.parent / 'build.json', binary.parent.parent / 'build.json'):
        if build.is_file():
            return json.loads(build.read_text())['commit']
    raise SystemExit('no build.json in the binary\'s installation: give --commit SHA')


def profile_of(binary, sha, explicit):
    if explicit:
        return explicit
    binary = Path(binary)
    for build in (binary.parent / 'build.json', binary.parent.parent / 'build.json'):
        if build.is_file():
            data = json.loads(build.read_text())
            if data.get('binary_sha256') == sha and data.get('profile'):
                return data['profile']
    if (binary.parent / '.fingerprint').is_dir():
        return {'debug': 'dev'}.get(binary.parent.name, binary.parent.name)
    return None


__all__ = [
    'boot_instructions', 'c_grammar', 'commit_of', 'compile_report', 'fixtures',
    'grammar_versions', 'headline_package', 'prepare_batch_world', 'prepare_headline',
    'profile_of', 'resolve_romacs_runtime', 'runtime_of', 'stage_install',
    'try_reuse_runtime', 'verify_headline_package', 'verify_reusable_runtime', 'wait_for_world',
]
