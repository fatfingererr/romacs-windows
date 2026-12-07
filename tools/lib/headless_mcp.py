"""Direct Unix-socket MCP client and paint synchronization for headless Romacs.

Speaks NDJSON JSON-RPC 2.0 directly to Romacs's native `server.sock` without
spawning an intermediate relay binary. Standard library only.
"""
import json
from pathlib import Path
import socket
import time

PROTOCOL = '2025-11-25'
# Match completed paints only, never `"diagnostic":"paint-submitted"`.
PAINT_MARKER = '"diagnostic":"paint"'


class McpError(RuntimeError):
    """A JSON-RPC or MCP tool failure returned by Romacs."""


class UnixMcpClient:
    """Short-lived or multi-call JSON-RPC client over Romacs's `server.sock`."""

    def __init__(self, socket_path: Path, timeout: float = 30.0, client_name: str = 'romacs-headless'):
        self.socket_path = Path(socket_path)
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(timeout)
        self.sock.connect(str(self.socket_path))
        self.stream = self.sock.makefile('rwb')
        self.next_id = 0
        self._instance: str | None = None
        self._schemas: dict[str, dict] | None = None
        self.server_info = self.rpc(
            'initialize',
            {'protocolVersion': PROTOCOL, 'capabilities': {}, 'clientInfo': {'name': client_name, 'version': '1'}},
            timeout=timeout,
        )
        self._write({'jsonrpc': '2.0', 'method': 'notifications/initialized', 'params': {}})

    def _write(self, payload: dict) -> None:
        data = (json.dumps(payload, ensure_ascii=False) + '\n').encode('utf-8')
        self.stream.write(data)
        self.stream.flush()

    def rpc(self, method: str, params: dict, timeout: float = 120.0) -> dict:
        self.next_id += 1
        req_id = self.next_id
        self.sock.settimeout(timeout)
        self._write({'jsonrpc': '2.0', 'id': req_id, 'method': method, 'params': params})
        while True:
            raw = self.stream.readline()
            if not raw:
                raise McpError(f'MCP socket closed before reply to {method}')
            reply = json.loads(raw.decode('utf-8'))
            if reply.get('id') == req_id:
                break
        if 'error' in reply:
            raise McpError(f'{method}: {reply["error"].get("message", reply["error"])}')
        return reply['result']

    def schemas(self, timeout: float = 30.0) -> dict[str, dict]:
        if self._schemas is None:
            listed = self.rpc('tools/list', {}, timeout=timeout)
            self._schemas = {t['name']: t.get('inputSchema', {}) for t in listed.get('tools', [])}
        return self._schemas

    def identity(self, timeout: float = 30.0) -> str:
        if self._instance is None:
            info = self.call('romacs_identity', {}, timeout=timeout)
            self._instance = info['instance']
        return self._instance

    def call(self, tool: str, arguments: dict | None = None, timeout: float = 120.0):
        args = dict(arguments or {})
        if tool != 'romacs_identity' and 'instance' not in args:
            props = self.schemas(timeout=min(timeout, 30.0)).get(tool, {}).get('properties', {})
            if 'instance' in props:
                args['instance'] = self.identity(timeout=min(timeout, 30.0))
        result = self.rpc('tools/call', {'name': tool, 'arguments': args}, timeout=timeout)
        text = ''.join(item.get('text', '') for item in result.get('content', []))
        if result.get('isError'):
            raise McpError(f'{tool}: {text}')
        if tool == 'romacs_eval':
            return text
        try:
            return json.loads(text)
        except ValueError:
            return text

    def close(self) -> None:
        try:
            self.stream.close()
        finally:
            self.sock.close()

    def __enter__(self) -> 'UnixMcpClient':
        return self

    def __exit__(self, *_) -> None:
        self.close()


def count_paints(editor_log: Path) -> int:
    if not editor_log.is_file():
        return 0
    return editor_log.read_text(errors='replace').count(PAINT_MARKER)


def wait_for_paint(editor_log: Path, previous_count: int, timeout: float = 5.0) -> int:
    """Wait until `editor_log` records a completed paint beyond PREVIOUS_COUNT."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        current = count_paints(editor_log)
        if current > previous_count:
            return current
        time.sleep(0.03)
    raise TimeoutError(f'timed out after {timeout:g}s waiting for completed paint in {editor_log}')
