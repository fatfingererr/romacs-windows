"""An editor's death while its terminal is pressed, on Windows.   terminal_end_windows.py TEST-EXE [OUT]

TEST-EXE is the GUI crate's `all` test program (`cargo test -p romacs-vm-gui --test all --no-run`).

Runs the GUI crate's `all` test program on its fixture `fixture_a_pressed_terminal_waits_to_be_ended` (a Service, a
terminal running ping in a test-owned folder, input until a send is refused), waits for READY, then ends that process
by its own handle (TerminateProcess, as a crash or End Task would). Then, reading only: how long until the shell's
folder can be removed (the shell and ping ended), and whether the helpers the fixture started (its children, by number
and creation time, at least one) are still running. Nothing is ended but the fixture. Prints PASS or FAIL, also into OUT when given."""
import os, shutil, subprocess, sys, tempfile, threading, time

EXE, OUT = sys.argv[1], (sys.argv[2] if len(sys.argv) > 2 else None)
FOLDER = os.path.join(tempfile.gettempdir(), f'romacs-terminal-end-{os.getpid()} 終端')
shutil.rmtree(FOLDER, ignore_errors=True); os.makedirs(FOLDER)
lines = []
start = time.time()
env = dict(os.environ, ROMACS_FIXTURE_DIR=FOLDER)
p = subprocess.Popen([EXE, 'terminal_service_windows::fixture_a_pressed_terminal_waits_to_be_ended', '--exact', '--ignored', '--nocapture', '--test-threads', '1'],
                     stdout=subprocess.PIPE, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, env=env)
ready = threading.Event()


def read():
    for raw in p.stdout:
        line = raw.decode('utf-8', 'replace').rstrip()
        lines.append(line)
        if 'READY' in line: ready.set()


threading.Thread(target=read, daemon=True).start()
CHILDREN = r"""Get-CimInstance Win32_Process -Filter "ParentProcessId=PARENT" | ? { $_.CommandLine -like '*--terminal-helper*' } | % { "$($_.ProcessId) $($_.CreationDate.ToString('o'))" }"""
STILL = r"""$p = Get-CimInstance Win32_Process -Filter "ProcessId=PID"; if ($p -and $p.CreationDate.ToString('o') -eq 'MADE') { 'running' }"""


def ps(script):
    return subprocess.run(['powershell', '-NoProfile', '-Command', script], capture_output=True, text=True, timeout=30).stdout


def children():
    """The fixture's own helpers: its children that are terminal helpers, as (number, creation time)."""
    return [tuple(l.split(' ', 1)) for l in ps(CHILDREN.replace('PARENT', str(p.pid))).splitlines() if l.strip()]


def still(helpers):
    """Those of HELPERS still running: the same number with the same creation time."""
    return [h for h in helpers if ps(STILL.replace('PID', h[0]).replace('MADE', h[1])).strip() == 'running']


report = []
if not ready.wait(180):
    p.kill(); p.wait(30); report.append('FAIL: the fixture never said READY'); report += lines[-20:]
else:
    mine = children()
    report.append(f'fixture: {[l for l in lines if "READY" in l][0]}; its helpers: {[h[0] for h in mine]}')
    ended = time.time(); p.kill(); p.wait(30)
    report.append(f'the fixture (the editor) ended by its handle at {ended - start:.1f} s')
    folder_free = None
    while time.time() - ended < 60:
        try:
            os.rmdir(FOLDER); folder_free = time.time() - ended; break
        except OSError:
            time.sleep(0.2)
    time.sleep(2)
    left = still(mine)
    report.append(f'the shell\'s folder free {folder_free:.1f} s after' if folder_free is not None else 'FAIL: the shell\'s folder still held 60 s after')
    report.append(f'its helpers still running: {[h[0] for h in left] or "none"}')
    report.append('PASS' if mine and folder_free is not None and folder_free < 15 and not left else 'FAIL')
if OUT:
    with open(OUT, 'w', encoding='utf-8', newline='\n') as f:
        f.write('\n'.join(report) + '\n')
print('\n'.join(report))
sys.exit(0 if report[-1] == 'PASS' else 1)
