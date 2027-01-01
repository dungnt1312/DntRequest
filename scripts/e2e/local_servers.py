"""Local HTTP test server (two ports) and a scripted OpenAI-compatible provider."""
import hashlib, json, threading, time, gzip, os, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs
from mcp_client import FIRST_PORT
API, OTHER, LLM = FIRST_PORT, FIRST_PORT + 1, FIRST_PORT + 2
STATE = {'depth': 0, 'login': 0}
class Quiet(BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    def log_message(self, *a): pass
    def body(self):
        n = int(self.headers.get('Content-Length') or 0); return self.rfile.read(n) if n else b''
    def out(self, status, data=b'', kind='application/json', extra=()):
        if isinstance(data, (dict, list)): data = json.dumps(data, ensure_ascii=False).encode()
        self.send_response(status)
        if kind: self.send_header('Content-Type', kind)
        for k, v in extra: self.send_header(k, v)
        if status != 204: self.send_header('Content-Length', str(len(data)))
        self.end_headers(); self.wfile.write(data)
    def chunk(self, b): self.wfile.write(b'%x\r\n' % len(b) + b + b'\r\n'); self.wfile.flush()
class Api(Quiet):
    log = None
    def handle_one(self):
        u = urlparse(self.path); p = u.path; body = self.body()
        with open(self.log, 'a', encoding='utf8') as f:
            f.write(json.dumps({'t': time.time(), 'port': self.server.server_port, 'm': self.command, 'path': self.path, 'headers': dict(self.headers), 'body': body.decode('utf8', 'replace')[:3000]}) + '\n')
        if p == '/login':
            STATE['login'] += 1; return self.out(200, {'access_token': f'captured-token-{STATE["login"]}-Zq81', 'user': 'ann'})
        if p == '/me': return self.out(200 if (self.headers.get('Authorization') or '').startswith('Bearer ') and len(self.headers['Authorization']) > 12 else 401, {'you': self.headers.get('Authorization'), 'x': self.headers.get('X-Token')})
        if p == '/guarded':
            # Only the hash of a token that is refused is written down, so that the secret scan finds nothing of the tests.
            sent = self.headers.get('X-Key') or ''; refused = os.path.join(os.path.dirname(self.log), 'refused-keys.txt')
            known = open(refused).read().split() if os.path.exists(refused) else []
            return self.out(401 if hashlib.sha256(sent.encode()).hexdigest() in known else 200, {'you': sent})
        if p == '/notes':
            # Gives back what was posted last, also by an app that has ended: the log of requests is the only file the secret scan skips.
            posted = [r['body'] for r in map(json.loads, open(self.log, encoding='utf8')) if r.get('m') == 'POST' and r['path'] == '/notes']
            return self.out(200, {'note': posted[-1] if posted else None})
        if p == '/metrics': STATE['depth'] += 7; return self.out(200, {'queue': {'depth': STATE['depth'], 'name': 'mail'}, 'ok': True})
        if p == '/big': return self.out(200, [{'id': i, 'name': f'Näme {i} 😀', 'tags': ['a', 'ü', '漢字'], 'v': i * 1.5} for i in range(62000)])
        if p == '/utf8':
            b = ('{"text":"' + 'Größe 漢字 😀 é ' * 400 + '"}').encode(); self.send_response(200); self.send_header('Content-Type', 'application/json; charset=utf-8'); self.send_header('Transfer-Encoding', 'chunked'); self.end_headers()
            for i in range(0, len(b), 7): self.chunk(b[i:i + 7])
            self.chunk(b''); return
        if p == '/html':
            t = '<!doctype html><html><head><title>Ω “odd” 😀</title><style>p{color:red}</style><script>var a="</p>";</script></head><body>' + ''.join(f'<p>İstanbul ẞ ﬁ {"é" * (i % 9)}&nbsp;&#x1F600; &lt;b&gt; &bogus; &#xD800; &#99999999; straße {i}<br><a href="x">k K</a></p>' for i in range(300)) + '<table><tr><td>漢<td>字</table><!-- ß --><unclosed <p>\u200b\u202eRTL</body>'
            return self.out(200, t.encode(), 'text/html; charset=utf-8')
        if p == '/html-latin1': return self.out(200, '<html><body><p>caf\xe9 na\xefve \xff</p></body></html>'.encode('latin1'), 'text/html; charset=iso-8859-1')
        if p == '/binary': return self.out(200, bytes(range(256)) * 200, 'application/octet-stream')
        if p == '/badutf8': return self.out(200, b'{"a":"\xff\xfe\xc3","b":"' + 'é'.encode() * 50 + b'\xe6\xbc"}')
        if p == '/empty': return self.out(200, b'', None)
        if p == '/204': return self.out(204, b'', None)
        if p == '/slow':
            self.send_response(200); self.send_header('Content-Type', 'text/plain; charset=utf-8'); self.send_header('Transfer-Encoding', 'chunked'); self.end_headers()
            try:
                for i in range(60): self.chunk(f'größe {i}\n'.encode()); time.sleep(1)
                self.chunk(b'')
            except OSError:
                with open(self.log, 'a') as f: f.write(json.dumps({'t': time.time(), 'event': 'slow: client left'}) + '\n')
            return
        if p == '/events':
            self.send_response(200); self.send_header('Content-Type', 'text/event-stream'); self.send_header('Transfer-Encoding', 'chunked'); self.end_headers()
            for i in range(12): self.chunk(f'id: {i}\nevent: {"price.changed" if i % 3 else "ping"}\ndata: {{"item": {i}, "price": {i * 1.5}, "currency": "EUR"}}\n\n'.encode()); time.sleep(.02)
            self.chunk(b''); return
        if p.startswith('/hop/'):
            n = int(p[5:]); return self.out(302, b'', None, [('Location', f'/hop/{n - 1}' if n > 1 else '/cookies'), ('Set-Cookie', f'hop{n}=cookie-value-{n}-xyz; Path=/')])
        if p == '/cookies': return self.out(200, {'cookies': self.headers.get('Cookie')})
        if p == '/missing': return self.out(404, {'error': 'missing'})
        self.out(200, {'method': self.command, 'path': self.path, 'headers': dict(self.headers), 'body': body.decode('utf8', 'replace')})
    do_GET = do_POST = do_PUT = do_DELETE = do_PATCH = handle_one
class Llm(Quiet):
    log = script = None
    def do_GET(self): self.out(200, {'data': [{'id': 'fake-model'}]})
    def do_POST(self):
        b = json.loads(self.body()); open(self.log, 'a', encoding='utf8').write(json.dumps({'auth': self.headers.get('Authorization'), 'body': b}, ensure_ascii=False) + '\n')
        msgs = b['messages']; last = max(i for i, m in enumerate(msgs) if m['role'] == 'user'); c = msgs[last]['content']
        text = c if isinstance(c, str) else ' '.join(x.get('text', '') for x in c)
        step = sum(m['role'] == 'assistant' for m in msgs[last:]); plan = json.load(open(self.script, encoding='utf8'))
        steps = next((v for k, v in plan.items() if k in text), [{'text': 'No script for that.'}]); s = steps[min(step, len(steps) - 1)]
        ev = lambda d, f=None: {'choices': [{'index': 0, 'delta': d, 'finish_reason': f}]}
        out = [ev({'content': w + ' '}) for w in s.get('text', '').split(' ') if w]
        for i, (name, args) in enumerate(s.get('calls', [])):
            a = json.dumps(args, ensure_ascii=False); out.append(ev({'tool_calls': [{'index': i, 'id': f'c{time.time_ns()}{i}', 'type': 'function', 'function': {'name': name, 'arguments': ''}}]}))
            out += [ev({'tool_calls': [{'index': i, 'function': {'arguments': a[j:j + 9]}}]}) for j in range(0, len(a), 9)]
        out.append(ev({}, 'tool_calls' if s.get('calls') else 'stop'))
        self.send_response(200); self.send_header('Content-Type', 'text/event-stream'); self.send_header('Transfer-Encoding', 'chunked'); self.end_headers()
        try:
            for e in out: self.chunk(f'data: {json.dumps(e, ensure_ascii=False)}\n\n'.encode()); time.sleep(s.get('pause', .01))
            self.chunk(b'data: [DONE]\n\n'); self.chunk(b'')
        except OSError: open(self.log, 'a').write('{"event":"client left"}\n')
class Server(ThreadingHTTPServer):
    # On Windows a second run could listen on the same port, and each run would get requests of the other.
    allow_reuse_address = False
    def handle_error(self, request, address):
        # An app that ends leaves its connections open: not worth a page of text each. Anything else is told.
        if not isinstance(sys.exc_info()[1], ConnectionError): super().handle_error(request, address)
def start(folder):
    Api.log, Llm.log, Llm.script = (os.path.join(folder, n) for n in ('api.jsonl', 'llm.jsonl', 'llm-script.json'))
    for port, h in ((API, Api), (OTHER, Api), (LLM, Llm)): threading.Thread(target=Server(('127.0.0.1', port), h).serve_forever, daemon=True).start()
