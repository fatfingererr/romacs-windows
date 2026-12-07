"""The arms: each a browser MCP server an agent drives, in a fresh,
isolated browser profile per session.

  romacs           a private Romacs (its own HOME, runtime directory,
                   server socket and headless labwc), its browser_* tools
                   alone; a new browser profile before each session
  playwright       @playwright/mcp, --headless --isolated, system Chromium
  chrome-devtools  chrome-devtools-mcp, --headless --isolated, system
                   Chromium, usage statistics and CrUX lookups off

The npm packages are installed, pinned, under NPM_DIR (outside the
repository) on first use.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import types

HARNESS = Path(__file__).resolve().parent.parent
if str(HARNESS) not in sys.path:
    sys.path.insert(0, str(HARNESS))

import agent_live  # noqa: E402
import parity_live  # noqa: E402
from romacs_mcp_client import RomacsMcp  # noqa: E402

import transcript  # noqa: E402

NPM_DIR = Path(os.environ.get('ROMACS_AGENTBENCH_NPM', '~/.cache/romacs-agentbench/npm')).expanduser()
CHROMIUM = '/usr/bin/chromium'
PLAYWRIGHT = ('@playwright/mcp', '0.0.86', 'playwright-mcp')
DEVTOOLS = ('chrome-devtools-mcp', '1.15.0', 'chrome-devtools-mcp')


def git(directory, *args):
    return subprocess.run(['git', '-C', str(directory), *args], capture_output=True, text=True).stdout.strip()


class Arm:
    """One MCP server.  `start' readies it, `session(dir)' gives one
    session's MCP config and tool rules, `reset' runs before each session."""
    name = server = None

    def __init__(self):
        self.tools, self.version = [], {}

    def allowed(self):
        return [f'mcp__{self.server}']

    def denied(self):
        return []

    def offered_problem(self, offered):
        """Why the tools a session saw (its init event) are not this arm's
        alone, or None."""
        if offered is None:
            return 'no init event'
        prefix = f'mcp__{self.server}__'
        wanted = {prefix + t for t in self.exposed()} | {transcript.ANSWER_TOOL}
        extra = sorted(set(offered) - wanted)
        missing = sorted(wanted - set(offered))
        return f'offered {extra} beyond, missing {missing}' if extra or missing else None

    def exposed(self):
        return self.tools

    def meta(self):
        return {**self.version, 'tools': self.exposed(), 'escape_tools': transcript.escapes(self.exposed())}

    def reset(self):
        """Before a session: a fresh browser profile."""

    def end(self):
        """After a session: no browser of it left running."""

    def close(self):
        pass


class NpmArm(Arm):
    package = pin = binary = None

    def start(self, base_url, work):
        prefix = NPM_DIR / f'{self.binary}-{self.pin}'
        self.program = prefix / 'node_modules/.bin' / self.binary
        if not self.program.exists():
            prefix.mkdir(parents=True, exist_ok=True)
            subprocess.run(['npm', 'install', '--prefix', str(prefix), '--no-fund', '--no-audit', '--save-exact',
                            f'{self.package}@{self.pin}'], check=True, capture_output=True, text=True,
                           env={**os.environ, 'PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD': '1', 'PUPPETEER_SKIP_DOWNLOAD': '1'})
        self.work = work
        installed = json.loads((prefix / 'node_modules' / self.package / 'package.json').read_text())['version']
        if installed != self.pin:
            raise RuntimeError(f'{self.package}: {installed} installed, {self.pin} pinned')
        probe = Path(tempfile.mkdtemp(prefix=f'{self.name}-list-', dir=work))
        with RomacsMcp([str(self.program), *self.arguments(probe)], env=headless_env()) as client:
            self.tools = client.tools()
            self.version = {'package': self.package, 'version': installed,
                            'server': client.server.get('serverInfo'), 'chromium': chromium_version()}
        shutil.rmtree(probe, ignore_errors=True)

    def session(self, directory):
        return {'mcpServers': {self.server: {'command': str(self.program), 'args': self.arguments(directory)}}}


class Playwright(NpmArm):
    name, server = 'playwright', 'playwright'
    package, pin, binary = PLAYWRIGHT

    def arguments(self, directory):
        return ['--headless', '--isolated', '--executable-path', CHROMIUM, '--output-dir', str(directory)]


class DevTools(NpmArm):
    name, server = 'chrome-devtools', 'chrome_devtools'
    package, pin, binary = DEVTOOLS

    def arguments(self, directory):
        return ['--headless', '--isolated', '--executablePath', CHROMIUM, '--usageStatistics', 'false',
                '--performanceCrux', 'false']


def headless_env():
    """This environment without a display: a browser that tried to show
    itself fails instead of reaching the user's."""
    return {k: v for k, v in os.environ.items() if k not in ('DISPLAY', 'WAYLAND_DISPLAY')}


def chromium_version():
    return subprocess.run([CHROMIUM, '--version'], capture_output=True, text=True).stdout.strip()


class Romacs(Arm):
    name, server = 'romacs', 'romacs'

    def __init__(self, launcher, lisp, tools=parity_live.TOOLS):
        super().__init__()
        self.launcher, self.lisp, self.headless_tools = Path(launcher).resolve(), Path(lisp).resolve(), tools
        self.instance = None

    def start(self, base_url, work):
        args = types.SimpleNamespace(romacs=str(self.launcher), tools=self.headless_tools, emacsclient='emacsclient')
        self.instance = agent_live.Agents(args, work, 'ab', env_extra={'ROMACS_LISP_DIR': str(self.lisp)})
        a = self.instance
        a.client('-n')
        a.eval("(progn (require 'romacs-agent) (require 'romacs-browser) t)")
        self.socket = Path(a.env['XDG_RUNTIME_DIR']) / 'romacs' / a.name / 'server.sock'
        if not (self.socket.is_socket() and self.socket.is_relative_to(a.runtime)):
            raise RuntimeError(f'no private server socket at {self.socket}')
        self.relay = self.launcher.with_name('romacs-mcp')
        self.profiles = a.root / 'profiles'
        self.profiles.mkdir()
        with RomacsMcp.connect(self.socket, self.relay, a.env) as client:
            self.tools = client.tools()
            self.isolation(client, base_url)
        build = json.loads((self.launcher.parent.parent / 'build.json').read_text())
        self.version = {'binary_commit': build.get('commit'), 'binary': str(self.launcher),
                        'lisp': str(self.lisp), 'lisp_commit': git(self.lisp, 'rev-parse', 'HEAD'),
                        'lisp_dirty': bool(git(self.lisp, 'status', '--porcelain', '--', '.')),
                        'cef': self.cef}

    def isolation(self, client, base_url):
        """A value a page stores is gone after `reset': each session's
        profile is new, as --isolated gives the other arms."""
        self.reset()
        page = client.call('browser_open', url=base_url + '/')['page']
        client.call('browser_eval', page=page, expression="localStorage.setItem('agentbench', '1')")
        self.reset()
        page = client.call('browser_open', url=base_url + '/')['page']
        kept = client.call('browser_eval', page=page, expression="localStorage.getItem('agentbench')")
        self.cef = self.instance.eval('(plist-get (romacs-browser-status) :cef-version)').strip('"')
        self.reset()
        if kept.get('value') is not None:
            raise RuntimeError(f'the Romacs browser profile survived a reset: {kept}')

    def exposed(self):
        return [t for t in self.tools if t.startswith('browser_')]

    def denied(self):
        return [f'mcp__romacs__{t}' for t in self.tools if not t.startswith('browser_')]

    def session(self, directory):
        return {'mcpServers': {'romacs': {'command': str(self.relay), 'args': ['--socket', str(self.socket)]}}}

    def reset(self):
        self.end()
        profile = Path(tempfile.mkdtemp(prefix='p-', dir=self.profiles))
        self.instance.eval(f'(setq romacs-browser-profile-directory {parity_live.lisp_string(str(profile) + "/")})')

    def end(self):
        """The browser ended with its pages and their buffers, as the other
        arms' end with their session's process group."""
        pages = self.instance.eval('(progn (romacs-browser-shutdown) '
                                   '(dolist (b (buffer-list)) (when (buffer-local-value (quote romacs-browser-page) b) '
                                   '(kill-buffer b))) (plist-get (romacs-browser-status) :pages))')
        if pages not in ('0', 'nil'):
            raise RuntimeError(f'the Romacs browser kept {pages} pages after its shutdown')

    def close(self):
        if self.instance:
            self.instance.close()


def make(names, launcher, lisp):
    made = {'romacs': lambda: Romacs(launcher, lisp), 'playwright': Playwright, 'chrome-devtools': DevTools}
    unknown = set(names) - set(made)
    if unknown:
        raise ValueError(f'unknown arms {sorted(unknown)}; known: {sorted(made)}')
    return [made[n]() for n in names]
