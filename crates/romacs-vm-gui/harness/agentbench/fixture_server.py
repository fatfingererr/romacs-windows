"""The fixture server, on 127.0.0.1 at a free port (tasks/README.md):

  GET /PATH   a file of fixtures/
  POST /log   a JSON object, appended to the session's events
  POST /echo  a form, appended as {"event": "echo", "form": ...} and
              answered with the fields in <pre id="echo-json">
  GET /meta   {"fixtureDir": ...}: where the session's copy of the
              fixtures is (a file to upload)
"""
import html
import http.server
import json
import threading
from urllib.parse import parse_qs, urlsplit


class FixtureServer:
    def __init__(self, directory):
        self.events, self.lock, self.meta_dir = [], threading.Lock(), str(directory)
        server = self

        class Handler(http.server.SimpleHTTPRequestHandler):
            def __init__(self, *args, **kwargs):
                super().__init__(*args, directory=str(directory), **kwargs)

            def do_GET(self):
                if urlsplit(self.path).path == '/meta':
                    return self.reply(200, 'application/json', json.dumps({'fixtureDir': server.meta_dir}))
                return super().do_GET()

            def do_POST(self):
                body = self.rfile.read(int(self.headers.get('Content-Length') or 0)).decode('utf-8', 'replace')
                path = urlsplit(self.path).path
                if path == '/log':
                    try:
                        event = json.loads(body)
                    except ValueError:
                        return self.reply(400, 'application/json', '{"ok": false}')
                    server.record(event)
                    return self.reply(200, 'application/json', '{"ok": true}')
                if path == '/echo':
                    form = {k: v[0] if len(v) == 1 else v for k, v in parse_qs(body, keep_blank_values=True).items()}
                    server.record({'event': 'echo', 'form': form})
                    shown = html.escape(json.dumps({'status': 'received', 'form': form}, indent=2))
                    return self.reply(200, 'text/html; charset=utf-8',
                                      f'<!doctype html><title>Received</title><pre id="echo-json">{shown}</pre>')
                return self.reply(404, 'text/plain', 'no such endpoint')

            def reply(self, status, kind, text):
                data = text.encode()
                self.send_response(status)
                self.send_header('Content-Type', kind)
                self.send_header('Content-Length', str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def log_message(self, *_):
                pass

        self.httpd = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        self.base = f'http://127.0.0.1:{self.httpd.server_port}'
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()

    def record(self, event):
        with self.lock:
            self.events.append(event)

    def take(self):
        """The events since the last take, emptied."""
        with self.lock:
            taken, self.events = self.events, []
        return taken

    def close(self):
        self.httpd.shutdown()
        self.httpd.server_close()
