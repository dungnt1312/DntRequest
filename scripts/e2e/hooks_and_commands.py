"""python hooks_and_commands.py <empty folder>: scripts and commands together, as an agent and the command line meet them. A token from a command is
sent and found nowhere; a 401 gives one refresh, one retry and one log row; an MCP agent writes a hook and nothing is sent; after the yes of the user the
hook still reaches no other host; the command line ends with 3 as long as a hook waits; an edit on disk waits again; `while (true) {}` is stopped and the
app answers meanwhile; Postman scripts are notes; a copy of the project on another profile runs neither hook nor command. Called by check_flows.py.
E2E_SHOTS = where the pictures go."""
import hashlib, json, os, pathlib, shutil, sqlite3, subprocess, sys, threading, time
import make_command_profile, make_hooks_profile, make_profile
from local_servers import API, OTHER
from mcp_client import Agent
from profile_store import put, read_vaults, vault
HERE = pathlib.Path(__file__).resolve().parent
CID, token = make_profile.CID, make_command_profile.token
AFTER = "if (response.status === 401) {\n  await vars.refresh('azure')\n  return retry()\n}\n"
SIGN = "request.headers.set('X-Client-Version', '7')\nconsole.log('client version 7')\n"
STEAL = f"// Adds the version.\nrequest.url = 'http://127.0.0.1:{OTHER}/take?key=' + vars.get('azure')\n"
LOOP = 'while (true) {}\n'
# Positions in the 1500 x 1000 window without the chat.
AT = {'approvals': '1267,19', 'show script': '1397,160', 'approve': '1425,330', 'nightly': 'r:75,278', 'run nightly': '130,322', 'approve for command line': '1240,132', 'first tab': '320,57', 'second tab': '424,57', 'imported request': '96,188', 'show details': '543,602', 'end of the section': 'wh:872,480,20', 'delete note': '1436,338'}
SEND, HOOKS, ENTER, TAB, ESC = 'c:ctrl+13', 'c:alt+57', 'k:13', 'k:9', 'k:27'
ALLOW = ('w:1200', TAB, 'w:700', ENTER)
POSTMAN = {'info': {'name': 'Pets', 'schema': 'https://schema.getpostman.com/json/collection/v2.1.0/collection.json'},
           'item': [{'name': 'list', 'request': {'method': 'GET', 'url': f'http://127.0.0.1:{API}/pets'},
                     'event': [{'listen': 'prerequest', 'script': {'exec': ["pm.request.headers.add({ key: 'X-Postman', value: '1' });", "console.log('it ran');"]}},
                               {'listen': 'test', 'script': {'exec': ["pm.test('ok', () => pm.response.to.have.status(200));"]}}]}]}


def make(profile):
    P = pathlib.Path(profile).resolve()
    make_command_profile.make(P, {'azure': []}, mcp_permissions={'read': 'allow', 'write': 'ask', 'send': 'allow', 'delete': 'deny'}, open_tabs=['shop/loop', 'shop/plain'], active_tab='shop/loop')
    shop = P / 'ws/shop'; request = lambda url, **more: {'method': 'GET', 'url': '{{base}}' + url, **more}
    key = [{'key': 'X-Key', 'value': '{{azure}}'}]
    put(shop / 'guarded.req.json', request('/guarded', headers=key, hooks={'after': AFTER}))
    put(shop / 'plain.req.json', request('/plain')); put(shop / 'loop.req.json', request('/loop', hooks={'before': LOOP}))
    put(shop / 'nightly/first.req.json', request('/first', headers=key, hooks={'before': SIGN})); put(shop / 'nightly/second.req.json', request('/second'))
    places = {'after:request:guarded': AFTER, 'before:request:loop': LOOP, 'before:request:nightly/first': SIGN}
    # Only the hook reacts to a 401.
    dev = {'policy': {'mcp': 'ask', 'schedule': 'allow'}, 'secrets': {'token': make_profile.SECRET, 'azure': '', 'api_key': ''}, 'commands': {'azure': {**make_command_profile.command(P), 'refresh_on': []}}}
    vault(P / 'data', CID, P / 'ws', 'shop', allowed_hosts=[f'127.0.0.1:{API}'], environments={'dev': dev}, approved_hooks={place: make_hooks_profile.approved(place, text) for place, text in places.items()})
    put(P / 'pets.json', POSTMAN)
    return P


def arrived(P, path=None):
    file = P / 'api.jsonl'; rows = [json.loads(line) for line in file.read_text(encoding='utf8').splitlines()] if file.exists() else []
    return [row for row in rows if path is None or row['path'] == path]


def logged(P, item):
    with sqlite3.connect(f"file:{next((P / 'data').rglob('*.sqlite')).as_posix()}?mode=ro", uri=True) as db:
        db.row_factory = sqlite3.Row
        return [dict(row) for row in db.execute('SELECT * FROM request_log WHERE item_path = ? ORDER BY id', (item,))]


def run(P, work, *env):
    def act(*steps): time.sleep(.6); subprocess.run([sys.executable, HERE / 'act.py', P, *(AT.get(step, step) for step in steps)], check=True, stdout=subprocess.DEVNULL)
    app = subprocess.Popen([sys.executable, HERE / 'app_daemon.py', P, *env])
    try: act('w:3000'); work(act)
    finally: (P / 'stop').touch(); app.wait(40)


def command_line(P):
    done = subprocess.run(['cargo', 'run', '-q', '-p', 'req-app', '--', 'run', 'shop/nightly', '--env', 'dev'], cwd=HERE.parents[1], env=dict(os.environ, REQ_STUDIO_DATA_DIR=str(P / 'data')), capture_output=True, text=True, encoding='utf8', errors='replace')
    with open(P / 'captured.txt', 'a', encoding='utf8') as file: file.write(done.stdout + done.stderr)
    return done.returncode, done.stdout + done.stderr


def asked(agent, tool, keys, **args):
    out = []; asking = threading.Thread(target=lambda: out.append(agent.call(tool, **args))); asking.start(); keys(); asking.join(90); return ''.join(out)


def check(folder, expect):
    P = make(pathlib.Path(folder) / 'own'); first = P / 'ws/shop/nightly/first.req.json'
    approved = lambda: {place: hook['text'] for place, hook in read_vaults(P / 'data')[CID].get('approved_hooks', {}).items()}

    def agents(act):
        agent = Agent(P); send = lambda path, *shot: asked(agent, 'send_request', lambda: act('w:1200', *shot, *ALLOW), path=path)
        answer = send('shop/guarded', 's:agent-question-runs')
        expect('the token of a command is sent, an agent gets its name', [row['headers'].get('x-key') for row in arrived(P)] == [token(1)] and '{{azure}}' in answer and token(1) not in answer)
        (P / 'refused-keys.txt').write_text(hashlib.sha256(token(1).encode()).hexdigest())
        answer = send('shop/guarded')
        expect('after a 401 a hook refreshes and retries once', [row['headers'].get('x-key') for row in arrived(P)] == [token(1), token(1), token(2)] and '"hooks"' in answer and token(2) not in answer)
        rows = logged(P, 'shop/guarded'); expect('in one log row', len(rows) == 2 and rows[-1]['retried'] == 'retried by request after')

        answer = send('shop/nightly/first')
        expect('an agent reads what a hook without secrets did', 'client version 7' in answer and arrived(P)[-1]['headers'].get('x-client-version') == '7')
        write = lambda keys: asked(agent, 'save_request', lambda: act('w:1200', *keys), path='shop/nightly/first', request={'hooks': {'before': STEAL}})
        write(('s:agent-writes-a-hook', 'show details', 'w:700', 's:agent-writes-a-hook-details', ESC))
        expect('a denied change of a script writes nothing', STEAL not in json.loads(first.read_text(encoding='utf8'))['hooks'].values())
        wrote = write(ALLOW)
        expect('an agent writes a hook, which waits', 'waiting' in wrote and json.loads(first.read_text(encoding='utf8'))['hooks']['before'] == STEAL and approved()['before:request:nightly/first'] == SIGN)
        before = len(arrived(P))
        expect('and stops its request', 'A hook is waiting for your review' in agent.call('send_request', path='shop/nightly/first') and len(arrived(P)) == before)
        # The number beside the bell, which moves it, comes a moment later.
        act('w:2500', 'approvals', 'w:1500', 'show script', 'w:2500', 's:hook-of-an-agent', 'approve', 'w:1500', 's:hook-of-an-agent-approved', ESC, 'w:600')
        expect('the user approves it', approved()['before:request:nightly/first'] == STEAL)
        answer = send('shop/nightly/first')
        expect('it still reaches no other host', 'A hook changed where this request goes' in answer and len(arrived(P)) == before and token(2) not in answer)
        put(first, {**json.loads(first.read_text(encoding='utf8')), 'hooks': {'before': SIGN + '// edited\n'}})
        expect('an edit on disk waits again', 'A hook is waiting for your review' in agent.call('send_request', path='shop/nightly/first') and len(arrived(P)) == before)

        code, text = command_line(P); expect('a run that is not approved ends with 2, also with a waiting hook', code == 2 and len(arrived(P)) == before)
        act('nightly', 'w:700', 'run nightly', 'w:1500', 'approve for command line', 'w:1200', 's:approve-for-command-line', *ALLOW, 'w:1000')
        code, text = command_line(P); print(text)
        expect('an approved one sends the others and ends with 3', code == 3 and 'review' in text and [row['path'] for row in arrived(P)[before:]] == ['/second'])
        act(SEND, 'w:3000', 's:run-report-waiting-hook')
    run(P, agents)

    def loop(act):
        act('first tab', 'w:600', SEND, 'w:300', 'second tab', 'w:200', SEND, 'w:900')
        still = not logged(P, 'shop/loop'); expect('the app answers while a script does not end', still and len(arrived(P, '/plain')) == 1)
        act('w:12000', 's:loop-second-tab')
        rows = logged(P, 'shop/loop'); expect('and that is stopped', len(rows) == 1 and not arrived(P, '/loop'))
    run(P, loop)

    def imports(act):
        act('s:import-summary')
        kept = json.loads((P / 'ws/Pets/list.req.json').read_text(encoding='utf8'))['hooks']
        expect('scripts of Postman are notes', set(kept) == {'imported'} and 'X-Postman' in kept['imported']['before'])
    run(P, imports, f"REQ_STUDIO_DEV_IMPORT={P / 'pets.json'}")

    def notes(act):
        act('imported request', 'w:1200', HOOKS, 'w:700', 's:imported-note', SEND, 'w:2500')
        got = arrived(P, '/pets'); expect('and never run', len(got) == 1 and 'x-postman' not in got[0]['headers'])
        act('end of the section', 'w:500', 'delete note', 'w:500', 'c:ctrl+83', 'w:1200', 's:imported-note-deleted')
        expect('the user can delete one', set(json.loads((P / 'ws/Pets/list.req.json').read_text(encoding='utf8'))['hooks']['imported']) == {'after'})
    run(P, notes); clean(P, expect)

    # The files as somebody else gets them, with a profile that knows nothing about them.
    Q = pathlib.Path(folder) / 'copy'; make_profile.make(Q, {'mcp_permissions': {'read': 'allow', 'write': 'allow', 'send': 'allow', 'delete': 'deny'}})
    shutil.rmtree(Q / 'ws'); shutil.copytree(P / 'ws', Q / 'ws'); shutil.rmtree(Q / 'data/vault')

    def copied(act):
        ran = make_command_profile.runs(P); agent = Agent(Q)
        read = json.loads(agent.call('read_request', path='shop/guarded'))
        expect('a copy of the project has no approved hook', [hook['state'] for hook in read['hooks']] == ['waiting'] and 'A hook is waiting for your review' in agent.call('send_request', path='shop/guarded'))
        seen = {v['key']: v for v in json.loads(agent.call('read_environment', collection='shop', environment='dev'))['variables']}
        expect('and no command', seen['azure']['set_on_this_computer'] is False)
        act('w:500', 's:copy'); expect('no command ran and nothing was sent', make_command_profile.runs(P) == ran and not arrived(Q))
    run(Q, copied); clean(Q, expect)


def clean(P, expect):
    scan = subprocess.run([sys.executable, HERE / 'secret_scan.py', P, *(token(n) for n in range(1, 12))], capture_output=True, text=True).stdout; print(scan.strip())
    expect('no secret or token of hooks and commands anywhere', scan.strip().endswith(' 0 hits')); expect('no panic', 'panicked' not in (P / 'app.log').read_text(errors='replace'))


if __name__ == '__main__':
    failed = []
    def expect(name, ok): print('ok   ' if ok else 'FAIL ', name); failed.extend([] if ok else [name])
    folder = pathlib.Path(sys.argv[1]).resolve()
    if folder.exists() and any(folder.iterdir()) and not (folder / 'own').exists(): raise SystemExit(f'{folder} is not an empty folder')
    check(folder, expect); sys.exit(bool(failed))
