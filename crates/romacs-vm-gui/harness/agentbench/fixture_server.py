"""The fixture server: fixtures/ on 127.0.0.1 at a free port.  Every POST
(a form, or JSON) is logged, and log checks read the log; the answer is a
page that lists what arrived, as an echo service's would."""
import html
import http.server
import json
import threading
import time
from urllib.parse import parse_qs, urlsplit


class FixtureServer:
    def __init__(self, directory):
        self.log, self.lock = [], threading.Lock()
        server = self

        class Handler(http.server.SimpleHTTPRequestHandler):
            def __init__(self, *args, **kwargs):
                super().__init__(*args, directory=str(directory), **kwargs)

            def do_POST(self):
                body = self.rfile.read(int(self.headers.get('Content-Length') or 0)).decode('utf-8', 'replace')
                kind = self.headers.get('Content-Type', '')
                if 'json' in kind:
                    try:
                        fields = json.loads(body)
                    except ValueError:
                        fields = {'_raw': body}
                    if not isinstance(fields, dict):
                        fields = {'_value': fields}
                else:
                    fields = {k: v[0] if len(v) == 1 else v for k, v in parse_qs(body, keep_blank_values=True).items()}
                server.record(urlsplit(self.path).path, fields)
                rows = ''.join(f'<tr><th>{html.escape(k)}</th><td>{html.escape(json.dumps(v))}</td></tr>'
                               for k, v in fields.items())
                page = f'<!doctype html><title>Received</title><h1>Received</h1><table>{rows}</table>'.encode()
                self.send_response(200)
                self.send_header('Content-Type', 'text/html; charset=utf-8')
                self.send_header('Content-Length', str(len(page)))
                self.end_headers()
                self.wfile.write(page)

            def log_message(self, *_):
                pass

        self.httpd = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        self.base = f'http://127.0.0.1:{self.httpd.server_port}'
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()

    def record(self, path, fields):
        with self.lock:
            self.log.append({'path': path, 'time': time.time(), 'fields': fields})

    def take(self):
        """The log since the last take, emptied."""
        with self.lock:
            taken, self.log = self.log, []
        return taken

    def close(self):
        self.httpd.shutdown()
        self.httpd.server_close()
