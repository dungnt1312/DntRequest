"""python check_hook_requests.py <empty folder>: what scripts do beside changing a request. The hooks of a collection sign each request, log in with
`send` when there is no session yet, keep the answer with `vars.set`, and after a 401 get another token from its command and `retry()`. Counted at the
server and in the log: one refresh, two exchanges, one row with the login below it. The written variable waits in Approvals until "Confirm".
Called by check_flows.py. E2E_SHOTS = where the pictures go."""
import hashlib, json, pathlib, sqlite3, subprocess, sys, threading
import make_command_profile, make_hooks_profile, make_profile
from check_command_secret import run
from local_servers import API
from mcp_client import Agent
from profile_store import put, read_vaults, vault
HERE = pathlib.Path(__file__).resolve().parent
CID, token = make_profile.CID, make_command_profile.token
BEFORE = '''const ts = time.now().toString();
request.headers.set("X-Timestamp", ts);
request.headers.set("X-Signature",
  crypto.hmacSha256(vars.get("signing_key"), ts + (request.body.text() ?? "")));
if (!vars.get("session")) {
  const login = await send("auth/login");
  vars.set("session", login.json().access_token);
}
request.headers.set("X-Session", vars.get("session"));
'''
# The example of the documentation, unchanged.
AFTER = '''if (response.status === 401) {
  await vars.refresh("token");
  return retry();
}
'''
# Positions in the 1500 x 1000 window without the chat.
AT = {'output': '599,616', 'approvals': '1267,19', 'approvals narrow': '850,19', 'show in monitor': '356,810', 'child row': '1000,194', 'split': '1025,59', 'left panel': '592,192', 'review all': '1413,117', 'confirm': '1427,160', 'show script': '1397,160', 'approve': '1425,434'}
SEND = 'c:ctrl+13'


def make(profile, waiting=(), mcp='allow'):
    P = pathlib.Path(profile).resolve(); allow = {'read': 'allow', 'write': 'allow', 'send': 'allow', 'delete': 'deny'}
    make_profile.make(P, {'mcp_permissions': allow}); shop = P / 'ws/shop'
    (P / 'token-tool.py').write_text(make_command_profile.TOOL, encoding='utf8')
    put(shop / 'orders.req.json', {'method': 'GET', 'url': '{{base}}/guarded', 'headers': [{'key': 'X-Key', 'value': '{{token}}'}]})
    put(shop / 'collection.json', {**json.loads((shop / 'collection.json').read_text()), 'hooks': {'before': BEFORE, 'after': AFTER}})
    secret = lambda name, **more: {'key': name, 'value': '', 'secret': True, 'enabled': True, **more}
    put(shop / 'environments/dev.env.json', {'name': 'dev', 'variables': [{'key': 'base', 'value': f'http://127.0.0.1:{API}'}, secret('token', source='command'), secret('signing_key')]})
    approved = {place: make_hooks_profile.approved(place, text) for place, text in (('before:folder:', BEFORE), ('after:folder:', AFTER)) if place not in waiting}
    # Without a status to refresh after: only the hook does it.
    trusted = {'policy': {'mcp': mcp}, 'secrets': {'token': '', 'signing_key': make_profile.PIN}, 'commands': {'token': {**make_command_profile.command(P), 'refresh_on': []}}}
    vault(P / 'data', CID, P / 'ws', 'shop', allowed_hosts=[f'127.0.0.1:{API}'], environments={'dev': trusted}, approved_hooks=approved)
    # The server refuses the first token only.
    (P / 'refused-keys.txt').write_text(hashlib.sha256(token(1).encode()).hexdigest())
    return P


def arrived(P):  # (path, token, session) of each request
    rows = [json.loads(line) for line in (P / 'api.jsonl').read_text(encoding='utf8').splitlines()]
    return [(row['path'], row['headers'].get('x-key'), row['headers'].get('x-session')) for row in rows]


def logged(P):
    file = next((P / 'data').rglob('*.sqlite'))
    with sqlite3.connect(f'file:{file.as_posix()}?mode=ro', uri=True) as db:
        db.row_factory = sqlite3.Row
        return [dict(row) for row in db.execute('SELECT * FROM request_log ORDER BY id')]


def check(folder, expect):
    P = make(pathlib.Path(folder) / 'login')
    stored = lambda: read_vaults(P / 'data')[CID]['environments']['dev']['secrets'].get('session')

    def work(act_plain):
        act = lambda *steps: act_plain(*(AT.get(step, step) for step in steps))
        act(SEND, 'w:5000')
        got = arrived(P); first = got[0][0] == '/login' and len(got) == 3
        expect('a hook logs in, and a 401 gives one refresh and one more request', first and [row[:2] for row in got[1:]] == [('/guarded', token(1)), ('/guarded', token(2))] and make_command_profile.runs(P) == 2)
        expect('both have the session of the login', first and got[1][2] == got[2][2] and got[1][2].startswith('captured-token-'))
        rows = logged(P); outer = [row for row in rows if row['item_path'] == 'shop/orders']; inner = [row for row in rows if row['item_path'] == 'shop/auth/login']
        expect('one log row says that the hook retried', len(outer) == 1 and (outer[0]['status'], outer[0]['retried']) == (200, 'retried by collection after'))
        expect('and the login is a row below it', len(inner) == 1 and len(rows) == 2 and inner[0]['parent_send_id'] == outer[0]['send_id'] and inner[0]['sent_by_hook'] == 'collection before of shop/orders')
        act('output', 'w:500', 's:hooks-output'); expect('the variable is not stored without a yes', not stored())
        act('show in monitor', 'w:2000', 's:monitor-send', 'child row', 'w:1200', 's:monitor-login')
        # The left one of two panels is 405 px wide then.
        act('k:27', 'w:500', 's:monitor-list', 'k:27', 'w:800', 'z:1085,1000', 'w:900', 'split', 'w:1500', 's:hooks-output-405px')
        act('approvals narrow', 'w:1500', 's:approvals-write-narrow', 'z:1500,1000', 'w:900', 's:approvals-write')
        act('review all', 'w:1500', 's:approvals-write-review-all', 'k:27', 'w:500', 'confirm', 'w:1500', 's:approvals-write-confirmed')
        expect('"Confirm" stores no value itself', not stored() and len(arrived(P)) == 3)
        answer = Agent(P).call('send_request', path='shop/orders'); got = arrived(P)
        expect('the next send stores what its hook got', len(got) == 5 and stored() == got[-1][2] and stored().startswith('captured-token-'))
        expect('and an agent sees names only', stored() not in answer and token(2) not in answer and make_profile.PIN not in answer)
        Agent(P).call('send_request', path='shop/orders'); expect('then no login is needed', len(arrived(P)) == 6)
    run(P, work); clean(P, expect)

    P2 = make(pathlib.Path(folder) / 'asks', ['before:folder:'], 'ask')

    def asks(act_plain):
        act = lambda *steps: act_plain(*(AT.get(step, step) for step in steps))
        act('approvals', 'w:1500', 'show script', 'w:2000', 's:approvals-script-names', 'approve', 'w:1500')
        expect('approving a script covers the names in its text', len(read_vaults(P2 / 'data')[CID].get('confirmed_hook_writes', {}).get('before:folder:', [])) == 1)
        out = []; asking = threading.Thread(target=lambda: out.append(Agent(P2).call('send_request', path='shop/orders'))); asking.start()
        # Tab to "Allow", Enter; then Esc.
        act('w:1500', 'k:9', 'w:700', 'k:13', 'w:2500', 's:question-of-a-hook', 'k:27'); asking.join(70)
        expect('a yes to the send of an agent is none to what its hook sends', 'failed, so nothing was sent' in ''.join(out) and not (P2 / 'api.jsonl').exists())
    run(P2, asks); clean(P2, expect)


def clean(P, expect):
    session = lambda n: f'captured-token-{n}-Zq81'
    logins = [session(n) for n in range(1, 12)] + [token(n) for n in range(1, 6)]
    scan = subprocess.run([sys.executable, HERE / 'secret_scan.py', P, *logins], capture_output=True, text=True).stdout; print(scan.strip())
    expect('no token of a login or a command anywhere', scan.strip().endswith(' 0 hits')); expect('no panic', 'panicked' not in (P / 'app.log').read_text(errors='replace'))


if __name__ == '__main__':
    failed = []
    def expect(name, ok): print('ok   ' if ok else 'FAIL ', name); failed.extend([] if ok else [name])
    folder = pathlib.Path(sys.argv[1]).resolve()
    if folder.exists() and any(folder.iterdir()) and not (folder / 'login').exists(): raise SystemExit(f'{folder} is not an empty folder')
    check(folder, expect); sys.exit(bool(failed))
