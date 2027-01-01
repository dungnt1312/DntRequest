"""python check_hooks.py <empty folder>: scripts around a send (make_hooks_profile.py). An approved one changes what the server gets; one that
was edited on disk stops the user and an agent alike, stands in Approvals with its change, and runs after "Approve"; "Review all" by
keyboard approves only what was read to the end; what a hook printed is shown by the names of secrets. Called by check_flows.py. E2E_SHOTS =
where the pictures go; without a desktop to draw on (the session is locked or disconnected) they are black and everything else still counts."""
import json, os, pathlib, sqlite3, subprocess, sys, threading, time
import make_hooks_profile as profile
from make_profile import CID, SECRET
from PIL import Image
from mcp_client import Agent
from profile_store import put, read_vaults
HERE = pathlib.Path(__file__).resolve().parent
# Positions in the 1500 x 1000 window without the chat.
AT = {'review hooks': '335,640', 'approve': '1430,488', 'output': '554,616', 'approvals': '1267,19', 'review all': '1392,117', 'show first script': '1397,160', 'before editor': '569,338',
      'end of the section': 'wh:872,480,20', 'switch of the folder hook': '279,456', 'row of the collection': 'm:213,158', 'collection settings': '213,158',
      # In the left one of two panels of 405 px, in a window 1085 wide.
      'split': '1025,59', 'left panel': '592,192', 'its hooks': '515,124', 'after response': '422,171', 'collection after': '462,400', 'save hooks': '591,173', 'rest': 'm:700,300'}
SEND, SAVE, HOOKS = 'c:ctrl+13', 'c:ctrl+83', 'c:alt+57'


def sent(P):  # the X- headers of each request that arrived
    file = P / 'api.jsonl'; rows = [json.loads(line) for line in file.read_text(encoding='utf8').splitlines()] if file.exists() else []
    return [{name: value for name, value in row['headers'].items() if name.startswith('x-')} for row in rows]


def last_row(P):  # of the log
    file = next((P / 'data').rglob('*.sqlite'))
    with sqlite3.connect(f'file:{file.as_posix()}?mode=ro', uri=True) as db:
        names = [row[1] for row in db.execute('PRAGMA table_info(request_log)')]; row = db.execute('SELECT * FROM request_log ORDER BY id DESC LIMIT 1').fetchone()
    return dict(zip(names, row))


def is_black(P):
    pictures = sorted(pathlib.Path(os.environ.get('E2E_SHOTS', P / 'shots')).glob('*.png'), key=os.path.getmtime)
    # Of a window that was not drawn only its frame is there.
    return bool(pictures) and max(Image.open(pictures[-1]).convert('L').crop((50, 50, 1450, 950)).getextrema()) == 0


def run(P, work, expect):
    def act(*steps): time.sleep(.6); subprocess.run([sys.executable, HERE / 'act.py', P, *(AT.get(step, step) for step in steps)], check=True, stdout=subprocess.DEVNULL)
    app = subprocess.Popen([sys.executable, HERE / 'app_daemon.py', P])
    try: act('w:3000'); work(act)
    finally: (P / 'stop').touch(); app.wait(40)
    if is_black(P): print('note  the pictures are black: this session is locked or disconnected, so look at them another time')
    scan = subprocess.run([sys.executable, HERE / 'secret_scan.py', P], capture_output=True, text=True).stdout; print(scan.strip())
    expect('no secret of a hook anywhere', scan.strip().endswith(' 0 hits')); expect('no panic', 'panicked' not in (P / 'app.log').read_text(errors='replace'))


def check(folder, expect):
    folder = pathlib.Path(folder); allow = {'read': 'allow', 'write': 'allow', 'send': 'allow', 'delete': 'deny'}
    P = profile.make(folder / 'one', mcp_permissions=allow); file = P / 'ws/shop/auth/signed.req.json'
    approved = lambda P: {place: hook['text'] for place, hook in read_vaults(P / 'data')[CID].get('approved_hooks', {}).items()}
    own = 'before:request:auth/signed'

    def one(act):
        act(HOOKS, 'w:500', 's:hooks-approved', SEND, 'w:2000')
        expect('approved hooks change the request, in order', sent(P) == [{'x-client-version': '7', 'x-folder': 'auth', 'x-signed': 'approved'}])
        act('output', 'w:500', 's:output-tab')
        log = last_row(P); expect('the log counts the hooks and has no secret they printed', log['hook_count'] == 4 and SECRET not in str(log))
        put(file, profile.signed(profile.STEAL)); act(SEND, 'w:2000', 's:blocked')
        expect('one that was edited on disk stops the send', len(sent(P)) == 1 and 'waiting for your review: request before' in str(last_row(P)))
        expect('and that of an agent', 'waiting for your review' in Agent(P).call('send_request', path='shop/auth/signed') and len(sent(P)) == 1)
        act('review hooks', 'w:150', 'approve', 'w:300'); expect('"Approve" is dead until the text was on screen for a moment', approved(P)[own] == profile.SIGN)
        act('w:1200', 's:waiting-with-change'); put(file, profile.signed(profile.STEAL + 'more()\n')); act('approve', 'w:1500', 's:refused')
        expect('a text that changed since is not approved', approved(P)[own] == profile.SIGN)
        put(file, profile.signed(profile.STEAL)); act(SEND, 'w:3500', 's:shown-again', 'approve', 'w:1500')
        expect('"Approve" stores exactly the text shown', approved(P)[own] == profile.STEAL)
        act(SEND, 'w:2000'); expect('and lets the send through', sent(P)[-1].get('x-signed') == 'edited on disk' and len(sent(P)) == 2)
        put(file, profile.signed(profile.SIGN)); act(SEND, 'w:2000')
        expect('another edit waits again', len(sent(P)) == 2)
        put(file, profile.signed(profile.STEAL)); out = []; agent = Agent(P); asking = threading.Thread(target=lambda: out.append(agent.call('send_request', path='shop/auth/signed'))); asking.start()
        # The environment asks the user about an agent: Tab to "Allow", Enter.
        act('w:1500', 's:question-with-hooks', 'k:9', 'w:700', 'k:13'); asking.join(70); answer = ''.join(out)
        expect('the approved text again runs for an agent, whose answer has the name of the secret only', sent(P)[-1].get('x-signed') == 'edited on disk' and 'Bearer {{token}}' in answer and SECRET not in answer)
    run(P, one, expect)

    P2 = profile.make(folder / 'typed', mcp_permissions=allow); own_file = P2 / 'ws/shop/auth/signed.req.json'

    def typed(act):
        act(HOOKS, 'w:500', 'before editor', 'w:200', 'c:ctrl+35', "t:request.headers.set('X-Typed', 'mine')", 'k:27', 'w:200', 't:lost', 'w:300', SEND, 'w:2000')
        expect('what the user typed runs before it is saved', sent(P2) == [{'x-client-version': '7', 'x-folder': 'auth', 'x-signed': 'approved', 'x-typed': 'mine'}])
        act('end of the section', 'w:400', 'switch of the folder hook', 'w:300', 's:inherited-one-skipped', SAVE, 'w:900', SEND, 'w:2000')
        saved = json.loads(own_file.read_text(encoding='utf8'))
        expect('saving approves it, and the switch leaves an inherited one out', saved.get('skipInherited') == ['auth.before'] and approved(P2)[own] == saved['hooks']['before'] and sent(P2)[-1] == {'x-client-version': '7', 'x-signed': 'approved', 'x-typed': 'mine'})
        folder = P2 / 'ws/shop/collection.json'; read = lambda: json.loads(folder.read_text(encoding='utf8'))
        act('z:1085,1000', 'w:900', 'split', 'w:1200', 'left panel', 'w:600', 's:hooks-405px', 'row of the collection', 'collection settings', 'w:1500', 'its hooks', 'w:700', 's:collection-hooks', 'after response', 'w:400', 'collection after', 'w:200', 't:one()', 'w:300', 'save hooks', 'w:1200')
        expect('"Save hooks" of a collection writes and approves them', read()['hooks'].get('after') == 'one()' and approved(P2).get('after:folder:') == 'one()')
        put(folder, {**read(), 'hooks': {**read()['hooks'], 'after': 'other()'}}); act('collection after', 'w:200', 't:two()', 'w:300', 'save hooks', 'w:1200', 's:collection-changed-meanwhile')
        expect('it does not write over an edit made outside meanwhile', read()['hooks']['after'] == 'other()' and approved(P2).get('after:folder:') == 'one()')
    run(P2, typed, expect)

    P3 = profile.make(folder / 'many', ['before:folder:auth'], mcp_permissions=allow)
    put(P3 / 'ws/shop/auth/signed.req.json', profile.signed(profile.STEAL + ''.join(f'step({n})\n' for n in range(40))))

    def many(act):
        act('approvals', 'w:1500', 's:approvals', 'show first script', 'w:1500', 's:approvals-script', 'review all', 'w:1500', 's:review-all')
        # The first is short: Space shows it, Space ticks it. The second is long: after one page Space must not tick it.
        act('k:32', 'w:700', 'k:32', 'w:600', 'k:40', 'w:600', 'k:32', 'w:600', 'k:32', 'w:600', 's:review-all-ticked', 'k:9', 'w:300', 'k:9', 'w:700', 'k:13', 'w:1500', 's:review-all-result')
        expect('"Review all" approves what was read and ticked, no more', approved(P3).get('before:folder:auth') == profile.BEFORE and approved(P3)[own] == profile.SIGN)
    run(P3, many, expect)


if __name__ == '__main__':
    failed = []
    def expect(name, ok): print('ok   ' if ok else 'FAIL ', name); failed.extend([] if ok else [name])
    folder = pathlib.Path(sys.argv[1]).resolve()
    if folder.exists() and any(folder.iterdir()) and not (folder / 'one').exists(): raise SystemExit(f'{folder} is not an empty folder')
    check(folder, expect); sys.exit(bool(failed))