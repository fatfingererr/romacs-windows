"""Pinned inputs and sample summaries for perfbench's headline rows."""
from hashlib import sha256
from itertools import chain
from math import ceil
import re
from statistics import median
from typing import NamedTuple

MIN_BYTES = 23_405_508
CORPUS_SHA = '8ff3d02e0c77035313aab4f14543831feed4694322bf7740962598ef5f915208'
TYPING_BYTES = 6_500_000
LISP_COPIES = 24  # 8.13 MB of complete top-level forms from pinned subr.el.
MARKERS = 20_000
STREAM_STEPS = {1_000_000: 640, 100_000_000: 512}
STREAM_GAP = .02
STREAM_TYPING_STEPS = 256
MIN_KEYS_FOR_P99 = 200
GUI = ('typing', 'stream', 'stream-typing')
PACKAGES = {
    'gptel': ('https://github.com/karthink/gptel', '33b7af7113580c32af7a8593766d33f16b926973'),
    'markdown-mode': ('https://github.com/jrblevin/markdown-mode', '1f72cefa6a4b759f90e335e4908725a721b17ad9'),
}


class Workload(NamedTuple):
    name: str
    operation: str
    markers: int = 0
    size: int = 0


ROWS = (
    *(Workload(f'{prefix}{command} 23.4 MB {variant}', f'{prefix}{command}'.strip(), markers)
      for prefix in ('', 'undo ') for command in ('keep-lines', 'flush-lines')
      for variant, markers in (('plain', 0), ('20K occur markers', MARKERS))),
    Workload('first M-> in 8.13 MB Elisp', 'end-of-buffer'),
    Workload('first key at end of 8.13 MB Elisp', 'key'),
    Workload('visit edit save 100 MB', 'save', size=100_000_000),
    Workload('visit edit save 1 GB', 'save', size=1_000_000_000),
    Workload('type during keep-lines 6.5 MB', 'typing'),
    Workload('stream 100-byte chunk into 1 MB chat', 'stream', size=1_000_000),
    Workload('stream 100-byte chunk into 100 MB chat', 'stream', size=100_000_000),
    Workload('type while two 1 MB chats stream', 'stream-typing', size=1_000_000),
)

NOTES = {
    'keep-lines': 'keep lines matching [a-z]',
    'flush-lines': 'flush lines matching ^[ tab]*$',
    'end-of-buffer': 'cold end-of-buffer and final-line fontification in batch',
    'key': 'cold self-insert and final-line fontification and paren work in batch',
    'save': 'one character replaced and saved in batch; peak RSS includes editor startup',
    'typing': 'native keys sent during the job; stall is the longest gap between served main-loop ticks',
    'stream': '100-byte chunks with redisplay after each; initial response bytes exclude chat framing',
    'stream-typing': 'two visible chats with 256 interleaved 100-byte chunks each; keys go to the first chat',
}


def stream_steps(case):
    return (2, STREAM_TYPING_STEPS) if case.operation == 'stream-typing' else (1, STREAM_STEPS[case.size])


def corpus_paths(tree):
    tail = (p for root in ('lib-src', 'lwlib', 'oldXMenu', 'test') for p in (tree / root).rglob('*')
            if p.suffix in ('.c', '.h', '.el'))
    return chain.from_iterable(sorted(group, key=str) for group in (
        (tree / 'src').glob('*.[ch]'), (tree / 'lisp').rglob('*.el'), tail))


def corpus(tree, minimum=MIN_BYTES):
    data = bytearray()
    for path in corpus_paths(tree):
        if not path.is_file() or path.is_symlink():
            continue
        source = path.read_bytes()
        if source.endswith(b'\n') and not re.search(rb'[^\t\n -~]', source):
            data.extend(source)
            if len(data) >= minimum:
                return bytes(data)
    raise ValueError(f'only {len(data)} eligible source bytes, need {minimum}')


def verify_corpus(data, expected=CORPUS_SHA):
    digest = sha256(data).hexdigest()
    if digest != expected:
        raise ValueError(f'headline corpus does not match its pinned SHA-256: {digest}, expected {expected}')
    return digest


def fixtures(tree, work):
    data = corpus(tree)
    pins = {'corpus_sha256': verify_corpus(data), 'corpus_bytes': len(data)}
    files = {'corpus': work / 'mixed.txt', 'typing': work / 'typing.txt', 'lisp': work / 'large.el'}
    files['corpus'].write_bytes(data)
    files['typing'].write_bytes(data[:TYPING_BYTES])
    # The last line has text to fontify at point-max after the first jump.
    lisp = (tree / 'lisp/subr.el').read_bytes() * LISP_COPIES + b';; End of the generated fixture.'
    files['lisp'].write_bytes(lisp)
    return files, pins | {'typing_bytes': TYPING_BYTES, 'elisp_bytes': len(lisp),
                          'elisp_source': 'lisp/subr.el', 'elisp_copies': LISP_COPIES}


def write_large(path, source, size):
    data = source.read_bytes()
    copies, tail = divmod(size, len(data))
    with path.open('wb') as out:
        for _ in range(copies):
            out.write(data)
        out.write(data[:tail])
    return data[:1]


def restore_large(path, size, first):
    with path.open('r+b') as saved:
        actual_size, actual_first = path.stat().st_size, saved.read(1)
        if (actual_size, actual_first) != (size, b'x'):
            raise ValueError(f'expected size {size} and first byte x after save, got {actual_size} and {actual_first!r}')
        saved.seek(0)
        saved.write(first)


def key_metrics(values):
    size = len(values)
    p99 = sorted(values)[ceil(size * .99) - 1] if size >= MIN_KEYS_FOR_P99 else None
    return {'key_count': size, 'key_p99': p99, 'key_max': max(values, default=None)}


def figures(samples, failed=None):
    """Summarize complete rounds and keep every individual sample."""
    measures = {'wall': median, 'instructions': median, 'sync_wall': median, 'job_chunk_wall': median,
                'peak_rss_kib': max, 'block': max}
    figures = {}
    for metric, summarize in measures.items():
        values = [sample.get(metric) for sample in samples]
        figures[metric] = summarize(values) if values and None not in values and not failed else None
    figures['key_p99'] = None
    if not failed and any('key_latencies' in sample for sample in samples):
        latencies = [delay for sample in samples for delay in sample.get('key_latencies', ())]
        figures.update(key_metrics(latencies))
    if failed:
        return figures | {'samples': samples, 'failed': failed}
    for sample in samples:
        for metric, share in sample.get('unresolved', {}).items():
            unresolved = figures.setdefault('unresolved', {})
            unresolved[metric] = max(share, unresolved.get(metric, 0))
    return figures | {'samples': samples, 'check': samples[0]['check']}
