"""Pure pixel and presentation accounting."""
from bisect import bisect_left
from collections import Counter
from dataclasses import dataclass
from hashlib import sha256
from math import ceil
from statistics import median, pstdev
import re

GRACE_NS = 1_000_000
BG = (24, 24, 24)
CURSOR = (255, 0, 255)
TOLERANCE = 8
# Antialiased fringes stay below this channel distance from the background,
# so recolouring a glyph keeps its ink mask.
INK_DELTA = 48
Box = tuple[int, int, int, int]
# Scan the large calibration region in C. Alpha is immaterial.
MAGENTA = re.compile(rb"[\xf7-\xff][\x00-\x08][\xf7-\xff]")


@dataclass(frozen=True)
class Frame:
    seq: int
    ns: int
    commit_ns: int | None
    roi: Box
    pixels: bytes | None
    losses: tuple[int, ...] = ()


def near(rgb, color):
    return all(abs(a - b) <= TOLERANCE for a, b in zip(rgb, color))


def caret_light(rgb, paper=BG) -> bool:
    """Whether RGB is PAPER lit by the caret's colour: the caret itself,
    its antialiased edge, or a glow around it (Romacs's soft caret)."""
    share = (rgb[0] - paper[0]) / (CURSOR[0] - paper[0])
    return 0 <= share <= 1 and near(rgb, [b + share*(c - b) for b, c in zip(paper, CURSOR)])


def dominant(pixels: bytes) -> tuple[int, ...]:
    """The commonest colour of PIXELS: the paper of a band around the caret."""
    return tuple(Counter(pixels[i:i+3] for i in range(0, len(pixels), 4)).most_common(1)[0][0])


def lit_paper(cell: bytes, width: int, paper=BG) -> list[tuple[int, ...]]:
    """Each column's paper as the caret's glow lights it: the column's
    commonest lit paper pixel short of the caret itself, else PAPER. A
    bar's glow is even down its height, so a glyph's fringe beside the
    caret is tinted as the paper above and below it is, while a glyph's
    own caret-coloured ink (a string's quote) is too few to be the paper."""
    lit = [Counter() for _ in range(width)]
    for i in range(0, len(cell), 4):
        rgb = tuple(cell[i:i+3])
        if caret_light(rgb, paper) and not near(rgb, CURSOR):
            lit[(i // 4) % width][rgb] += 1
    return [column.most_common(1)[0][0] if column else paper for column in lit]


def unlit(rgb, lit, paper=BG) -> tuple[float, ...]:
    """RGB with the caret's glow taken off: the glow blends CURSOR over the
    column by the share LIT, the column's lit paper, shows over PAPER."""
    share = (lit[0] - paper[0]) / (CURSOR[0] - paper[0])
    if share <= 0 or share >= 0.9:
        return tuple(rgb)
    return tuple((v - share*c) / (1 - share) for v, c in zip(rgb, CURSOR))


def ink(cell: bytes, width: int | None = None, paper=BG) -> bytes:
    """Which pixels of CELL are a glyph's: far from their PAPER and not
    caret light. Given the cell's WIDTH, each pixel is first unlit of the
    caret's glow its column shows."""
    lit = lit_paper(cell, width, paper) if width else None
    def far(i):
        rgb = cell[i:i+3]
        base = unlit(rgb, lit[(i // 4) % width], paper) if lit else rgb
        return max(abs(a - b) for a, b in zip(base, paper)) > INK_DELTA
    return bytes(far(i) and not caret_light(cell[i:i+3], paper) for i in range(0, len(cell), 4))


def caret_pixels(frame: Frame) -> list[tuple[int, int]]:
    """The (x, y) of each magenta caret pixel in FRAME's region."""
    width = frame.roi[2]
    return [(index % width, index // width) for match in MAGENTA.finditer(frame.pixels)
            if match.start() % 4 == 0 for index in [match.start() // 4]]


def cursor(frame: Frame) -> Box | None:
    if frame.pixels is None:
        return None
    left, top, _, _ = frame.roi
    hits = caret_pixels(frame)
    if not hits:
        return None
    xs, ys = zip(*hits)
    return left + min(xs), top + min(ys), max(xs) - min(xs) + 1, max(ys) - min(ys) + 1


# The widest empty run of columns or rows one caret can show inside its
# box: a glyph's stroke drawn over a block caret in the background colour.
CARET_GAP = 2


def widest_gap(values) -> int:
    """The longest run of integers missing between VALUES' least and greatest."""
    ordered = sorted(set(values))
    return max((b - a - 1 for a, b in zip(ordered, ordered[1:])), default=0)


def carets_apart(frame: Frame) -> bool:
    """Whether FRAME's magenta pixels leave more than CARET_GAP whole columns
    or rows empty inside their box: two carets, not one of whatever size or
    shape, nor one a glyph is drawn over."""
    hits = caret_pixels(frame) if frame.pixels is not None else []
    return bool(hits) and max(widest_gap(x for x, _ in hits), widest_gap(y for _, y in hits)) > CARET_GAP


def crop(frame: Frame, cell: Box) -> bytes | None:
    left, top, width, height = frame.roi
    x, y, w, h = cell
    if frame.pixels is None or not (left <= x <= x+w <= left+width and top <= y <= y+h <= top+height):
        return None
    return b''.join(frame.pixels[i:i+4*w] for row in range(y-top, y-top+h)
                    for i in [4 * (row * width + x-left)])


def under_cursor(frame: Frame, cell: Box) -> list[bool] | None:
    box = cursor(frame)
    if box is None:
        return None
    x, y, w, h = cell
    bx, by, bw, bh = box
    return [bx <= x+i % w < bx+bw and by <= y+i // w < by+bh for i in range(w*h)]


def mismatches(mask: bytes, final: bytes, pixels) -> int:
    return sum(mask[i] != final[i] for i in pixels)


def shows_letter(frame: Frame, mask: bytes, final: bytes, cell: Box) -> int | None:
    """Cell pixels the caret hides when the frame shows FINAL's letter, else None.

    A frame shows the letter when its ink is within a few pixels of the
    settled mask. Pixels inside the frame's caret box count as unknown when
    at least half the settled ink lies outside the box."""
    if not any(mask):
        return None
    allowed = max(3, sum(final) // 10)
    if mismatches(mask, final, range(len(final))) <= allowed:
        return 0
    hidden = under_cursor(frame, cell)
    if hidden is None:
        return None
    known = [i for i, h in enumerate(hidden) if not h]
    if mismatches(mask, final, known) > allowed or 2 * sum(final[i] for i in known) < sum(final):
        return None
    return len(hidden) - len(known)


def same_ink(mask: bytes, other: bytes) -> bool:
    """Whether MASK is OTHER's ink within the letter tolerance."""
    return mismatches(mask, other, range(len(other))) <= max(3, sum(other) // 10)


def settled_window(after: list[Frame], masks: list, settle_by: int | None) -> int:
    """How many frames after the key decide its settled mask.

    The frames before SETTLE_BY (the next key) when the cell settled among
    them on the ink it ends with, give or take a recoloured fringe, so a
    later key's recolouring cannot move this key's endpoint. Otherwise,
    as when another key's late closer stood there until after SETTLE_BY,
    every frame."""
    own = sum(f.ns < settle_by for f in after) if settle_by is not None else 0
    if (own >= 2 and masks[own-1] is not None and masks[own-2] == masks[own-1]
            and any(masks[own-1]) and same_ink(masks[own-1], masks[-1])):
        return own
    return len(after)


def frame_slots(stamps: list[int], t0: int, letter: int | None):
    first = bisect_left(stamps, t0 + GRACE_NS)
    second = first + 1
    return dict(first_possible_ns=stamps[first] if first < len(stamps) else None,
                second_possible_ns=stamps[second] if second < len(stamps) else None,
                frames_late=(max(0, bisect_left(stamps, letter) - first)
                             if letter is not None and second < len(stamps) else None))


def key_record(frames: list[Frame], t0: int, cell: Box, *, blank=False, settle_by=None, paper=BG):
    before = [f for f in frames if f.ns < t0]
    after = [f for f in frames if f.ns >= t0]
    record = dict(t0_ns=t0, cell=cell, tC_ns=None, tL_ns=None)
    baseline = crop(before[-1], cell) if before else None
    cells = [crop(frame, cell) for frame in after]
    if baseline is None or len(cells) < 2 or any(value is None for value in cells[-2:]):
        return record | dict(reason="missing baseline, settle frames or cell pixels")
    masks = [ink(value, cell[2], paper) if value is not None else None for value in cells]
    changed = next((f.ns for f, value in zip(after, cells) if value is not None and value != baseline), None)
    stamps = [f.ns for f in after]
    # An electric pair's closer can stand in the cell before the key; the
    # key moves it on, and its own settled ink is what the cell must show.
    prior = ink(baseline, cell[2], paper)
    window = settled_window(after, masks, None if blank else settle_by)
    after, masks = after[:window], masks[:window]
    final = masks[-1]
    record |= dict(tC_ns=changed, settled_mask_sha256=sha256(final).hexdigest(),
                   settled_ink_pixels=sum(final), settled_before_next_key=window < len(cells),
                   over_ink=any(prior))
    if masks[-2] != final:
        return record | dict(reason="insertion cell did not settle")
    if any(prior) and prior == final:
        return record | dict(reason="insertion cell shows the same ink before and after")
    if bool(any(final)) == blank:
        return record | dict(reason="settled pixels do not show the expected ink or space")
    if blank:
        return record | dict(reason=None)
    for frame, mask in zip(after, masks):
        if mask is None:
            return record | dict(reason="missing pixels before the first matching present")
        excluded = shows_letter(frame, mask, final, cell)
        if excluded is not None:
            break
    letter = frame.ns
    return (record | dict(tL_ns=letter, tL_cursor_pixels=excluded, reason=None)
            | frame_slots(stamps, t0, letter))


def percentile(values, p):
    return sorted(values)[ceil(p * len(values)) - 1] if values else None


def latency_summary(keys):
    letters = [key for key in keys if key.get("frames_late") is not None]
    ms = [(key["tL_ns"] - key["t0_ns"]) / 1e6 for key in letters]
    counts = Counter(key["frames_late"] for key in letters)
    n = len(letters)
    drawn = [r["key_to_drawn_ns"] / 1e6 for key in keys
             for r in key.get("receipts", ()) if r["key_to_drawn_ns"] is not None]
    return dict(n=n, first=counts[0]/n if n else None,
                two=(counts[0]+counts[1])/n if n else None, p50_ms=median(ms) if ms else None,
                p99_ms=percentile(ms, .99) if n >= 100 else None,
                drawn_n=len(drawn), drawn_p50_ms=median(drawn) if drawn else None,
                drawn_p99_ms=percentile(drawn, .99) if len(drawn) >= 100 else None)


def held_summary(stamps):
    values = [(b-a)/1e6 for a, b in zip(stamps, stamps[1:]) if a is not None and b is not None]
    mean = sum(values)/len(values) if values else 0
    return dict(n=len(values), p50_ms=median(values) if values else None,
                p95_ms=percentile(values, .95), max_ms=max(values, default=None),
                cv=pstdev(values)/mean if mean else None)


def refresh_summary(stamps, expected):
    gaps = [b-a for a, b in zip(stamps, stamps[1:])]
    typical = median(gaps) if gaps else 0
    mean = sum(gaps)/len(gaps) if gaps else 0
    return dict(n=len(gaps), median_hz=1e9/typical if typical else None,
                mean_hz=1e9/mean if mean else None,
                max_gap_ms=max(gaps, default=0)/1e6,
                long_gaps=sum(gap > 1.5e9/expected for gap in gaps),
                verified=len(gaps) >= 20 and abs(typical*expected/1e9-1) <= .06
                and abs(mean*expected/1e9-1) <= .10)
