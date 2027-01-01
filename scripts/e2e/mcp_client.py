"""A real MCP client over HTTP. Everything it gets is appended to <profile>/captured.txt for the secret scan."""
import json, os, pathlib, threading, urllib.request, urllib.error
# Two runs at the same time need E2E_PORT (the first of four ports) to be different.
# Below 49000: Windows reserves ranges above that for itself.
FIRST_PORT = int(os.environ.get('E2E_PORT', 48100))
PORT, TOKEN = FIRST_PORT + 3, 'e2e-bearer-token-0123456789'
class Agent:
    def __init__(self, profile, name='Claude Code', version='2.1', port=PORT, token=TOKEN):
        self.log, self.session, self.n, self.port, self.token = pathlib.Path(profile) / 'captured.txt', None, 0, port, token
        self.hello = self.post('initialize', {'protocolVersion': '2025-06-18', 'capabilities': {}, 'clientInfo': {'name': name, 'version': version}})
        self.post('notifications/initialized', {}, note=True)
    def post(self, method, params, note=False):
        self.n += 1; m = {'jsonrpc': '2.0', 'method': method, 'params': params, **({} if note else {'id': self.n})}
        q = urllib.request.Request(f'http://127.0.0.1:{self.port}/mcp', json.dumps(m).encode(), {'Authorization': f'Bearer {self.token}', 'Content-Type': 'application/json', 'Accept': 'application/json, text/event-stream', **({'Mcp-Session-Id': self.session} if self.session else {})})
        with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(q, timeout=200) as r:
            self.session = self.session or r.headers.get('Mcp-Session-Id'); t = r.read().decode()
        with open(self.log, 'a', encoding='utf8') as f: f.write(f'{method} {json.dumps(params.get("name", ""))} -> {t}\n')
        return json.loads(t)['result'] if t else None
    def call(self, tool, **args):
        r = self.post('tools/call', {'name': tool, 'arguments': args}); t = r['content'][0]['text']; print(('ERR ' if r['isError'] else 'ok  ') + tool, t[:900].replace('\n', ' ')); return t
    def later(self, tool, **args): t = threading.Thread(target=self.call, args=(tool,), kwargs=args); t.start(); return t
