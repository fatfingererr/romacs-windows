"""Pinned fixtures, C grammar detection, Romacs staging/reuse, and batch world preparation."""
import ctypes
import ctypes.util
import functools
import hashlib
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import traceback

import common


class _XXH128(ctypes.Structure):
    _fields_ = [('low64', ctypes.c_uint64), ('high64', ctypes.c_uint64)]


@functools.cache
def _xxh3_128_fn():
    """Load libxxhash's XXH3_128bits symbol via ctypes, or None if unavailable."""
    for name in (ctypes.util.find_library('xxhash'), 'libxxhash.so.0', 'libxxhash.so'):
        if not name:
            continue
        try:
            lib = ctypes.CDLL(name)
            fn = lib.XXH3_128bits
            fn.argtypes = [ctypes.c_char_p, ctypes.c_size_t]
            fn.restype = _XXH128
            return fn
        except (OSError, AttributeError):
            continue
    return None


def rlc_checksum(body):
    """16-byte little-endian xxh3-128 of an RLC7 artifact BODY (matching store.rs:195),
    or None if libxxhash is unavailable."""
    fn = _xxh3_128_fn()
    if fn is None:
        return None
    digest = fn(body, len(body))
    return struct.pack('<QQ', digest.low64, digest.high64)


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


def _compile_report_json(binary):
    """Read the compile-lisp-tree JSON report beside BINARY or its install root, or None."""
    for candidate in (binary.parent / 'compile-lisp.json', binary.parent.parent / 'compile-lisp.json',
                      binary.parent / 'compile-lisp.log', binary.parent.parent / 'compile-lisp.log'):
        if candidate.is_file():
            try:
                lines = [l.strip() for l in candidate.read_text(errors='replace').splitlines() if l.strip()]
                if lines and lines[-1].startswith('{'):
                    data = json.loads(lines[-1])
                    if isinstance(data, dict) and 'files' in data:
                        return data
            except (OSError, json.JSONDecodeError):
                pass
    return None


def _reusable_compile_summary(binary, store, report=None):
    """Summary metadata for a reused compiled store beside BINARY."""
    if isinstance(report, dict) and 'files' in report:
        not_compiled = len(report.get('source_only') or ()) + len(report.get('errors') or ())
        return {'files': report['files'], 'not_compiled': not_compiled,
                'seconds': 0.0, 'store_bytes': report.get('store_bytes', 0), 'reused': True}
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


def _id_cache_name(st):
    """Filename format used by romacs-vm's compiled_lisp store `ids/' cache."""
    return (f'{st.st_dev}-{st.st_ino}-{st.st_size}-'
            f'{st.st_mtime_ns // 10**9}.{st.st_mtime_ns % 10**9:09d}-'
            f'{st.st_ctime_ns // 10**9}.{st.st_ctime_ns % 10**9:09d}')


def _inspect_rlc_store(store, report):
    """Verify compiled store artifacts: RLC7 magic, full xxh3-128 payload checksum,
    byte floor, count floor, and covered `.el' paths."""
    if _xxh3_128_fn() is None:
        return None, None, 'cannot verify RLC7 xxh3-128 checksums: libxxhash unavailable'
    rlcs = list(store.glob('*/*/*.rlc'))
    if not rlcs:
        return None, None, 'compiled store has no .rlc artifacts'
    if report.get('store') and Path(report['store']).resolve() != store:
        return None, None, f'compile report store {report["store"]} does not match {store}'
    min_count = int(report.get('compiled', 0)) + int(report.get('compiled_before', 0))
    if min_count > 0 and len(rlcs) < min_count:
        return None, None, f'compiled store has {len(rlcs)} .rlc files, expected at least {min_count}'
    total_bytes = sum(p.stat().st_size for p in rlcs)
    min_bytes = int(report.get('artifact_bytes', 0))
    if min_bytes > 0 and total_bytes < min_bytes:
        return None, None, f'compiled store has {total_bytes} artifact bytes, expected at least {min_bytes}'
    covered = set()
    store_cutoff = None
    for rlc in rlcs:
        mtime = rlc.stat().st_mtime
        store_cutoff = mtime if store_cutoff is None else min(store_cutoff, mtime)
        raw = rlc.read_bytes()
        if len(raw) < 21 or not raw.startswith(b'RLC7\n'):
            return None, None, f'corrupt artifact without RLC7 magic: {rlc.name}'
        if rlc_checksum(raw[21:]) != raw[5:21]:
            return None, None, f'corrupt artifact checksum: {rlc.name}'
        head = raw[21:533]
        idx = head.find(b'\x00/lisp/')
        if idx != -1:
            end = head.find(b'.el', idx)
            if end != -1:
                covered.add(head[idx + 7:end + 3].decode('utf-8', 'replace'))
    return covered, store_cutoff, None


def _verify_lisp_sources(runtime, store, report, covered, store_cutoff):
    """Verify every runtime/lisp `.el' source is fresh, content-hashed in `ids/', and covered by `.rlc'."""
    lisp_dir = (runtime / 'lisp').resolve()
    el_files = sorted(lisp_dir.rglob('*.el'))
    if not el_files:
        return 'runtime/lisp has no .el sources'
    ids_dir = store / 'ids'
    if not ids_dir.is_dir():
        return 'compiled store missing ids/ content-hash cache'
    source_only = {Path(e['file']).resolve() for e in (report.get('source_only') or ()) if isinstance(e, dict) and e.get('file')}
    bundled = lisp_dir / 'bundled.json'
    if bundled.is_file() and bundled.stat().st_mtime > store_cutoff:
        return 'runtime/lisp/bundled.json is newer than compiled store'
    for src in el_files:
        resolved = src.resolve()
        rel = str(resolved.relative_to(lisp_dir))
        st = resolved.stat()
        if st.st_mtime > store_cutoff:
            return f'runtime/lisp/{rel} is newer than compiled store'
        id_file = ids_dir / _id_cache_name(st)
        if not id_file.is_file():
            return f'runtime/lisp/{rel} has no matching ids/ content hash entry'
        actual_sha = hashlib.sha256(resolved.read_bytes()).hexdigest()
        if id_file.read_text().strip() != actual_sha:
            return f'runtime/lisp/{rel} content sha256 disagrees with compiled store ids/ cache'
        if resolved not in source_only and rel not in covered:
            return f'missing compiled artifact for runtime/lisp/{rel}'
    return None


def verify_reusable_runtime(binary, runtime):
    """Verify whether BINARY + RUNTIME can safely reuse BINARY's compiled `.lisp'
    store without staging.  Fails closed: returns ((binary, runtime, store, meta), None)
    only when build.json provenance, binary SHA-256, compile report completeness,
    runtime match, RLC7 artifact coverage, and per-file `.el' SHA-256 hashes all pass."""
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
    report = _compile_report_json(binary)
    if not isinstance(report, dict) or 'artifact_bytes' not in report:
        return None, 'missing compile-lisp report provenance (compile-lisp.log or compile-lisp.json)'
    covered, store_cutoff, store_err = _inspect_rlc_store(store, report)
    if store_err:
        return None, store_err
    if src_err := _verify_lisp_sources(runtime, store, report, covered, store_cutoff):
        return None, src_err
    return (binary, runtime, store, _reusable_compile_summary(binary, store, report)), None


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
    'profile_of', 'resolve_romacs_runtime', 'rlc_checksum', 'runtime_of', 'stage_install',
    'try_reuse_runtime', 'verify_headline_package', 'verify_reusable_runtime', 'wait_for_world',
]
