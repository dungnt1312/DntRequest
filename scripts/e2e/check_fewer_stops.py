"""python check_fewer_stops.py <empty folder>: what agents may do without a stop, each with its limit. A chat in review mode sends with a variable
it only staged; an agent reads the masked output of the one hook that has the switch; a confirmed capture goes on after an edit of body and
headers and waits when its variable changes; a secret goes to a server without a certificate check only with the user's mark; a Postman
environment is imported with every value secret. The switch and the mark are written into the vault here, as after the user's click: the clicks
themselves are not checked. Called by check_flows.py."""
import hashlib, json, pathlib, subprocess, sys, threading, time
import make_hooks_profile, make_profile
from local_servers import API, OTHER
from mcp_client import Agent
from profile_store import put, read_vaults, vault
HERE = pathlib.Path(__file__).resolve().parent
CID = make_profile.CID
# Positions in the 1500 x 1000 window with the chat open.
AT = {'chat field': '1280,925', 'chat send': '1440,960'}
# Keys count only after a pause of a second with the question on screen, and Enter some time after the choice.
ALLOW = ('w:900', 'k:9', 'w:700', 'k:13')
STAGED, IMPORTED, SHORT = 'staged-value-4417', 'env-import-value-8823', 'q7z'
CAPTURE = {'from': 'body', 'path': '$.access_token', 'into': 'login_token'}
OPEN_HOOK, CLOSED_HOOK = "console.log('open ' + vars.get('token'))\n", "console.log('closed ' + vars.get('token'))\n"


def capture_yes(path, into):  # `capture_key` in req-core/src/capture_yes_key.rs
    address = ['dev', f'http://127.0.0.1:{API}', '', path, []]
    key = ['capture-yes-2', address, True, [CAPTURE['from'], CAPTURE['path'], '', into, 'environment', True]]
    return hashlib.sha256(json.dumps(key, separators=(',', ':')).encode()).hexdigest()


def make(P, marked):
    make_profile.make(P, {'chat_open': True, 'mcp_permissions': {'read': 'allow', 'write': 'ask', 'send': 'allow', 'delete': 'deny'}}); shop = P / 'ws/shop'
    request = lambda url, **more: {'method': 'GET', 'url': '{{base}}' + url, **more}
    put(shop / 'staged.req.json', request('/staged', headers=[{'key': 'X-Staged', 'value': '{{fresh}}'}]))
    put(shop / 'open.req.json', request('/open', hooks={'before': OPEN_HOOK})); put(shop / 'closed.req.json', request('/closed', hooks={'before': CLOSED_HOOK}))
    put(shop / 'login.req.json', {**request('/login', captures=[CAPTURE]), 'method': 'POST'})
    # The server on this port speaks plain HTTP: the check is whether the app lets the request go, not what comes back.
    put(shop / 'unchecked.req.json', {'method': 'GET', 'url': f'https://127.0.0.1:{OTHER}/', 'headers': [{'key': 'X-Key', 'value': '{{token}}'}], 'settings': {'verify_tls': False}})
    hooks = {f'before:request:{name}': make_hooks_profile.approved(f'before:request:{name}', text) for name, text in (('open', OPEN_HOOK), ('closed', CLOSED_HOOK))}
    hooks['before:request:open']['show_to_agents'] = True
    entry = f'127.0.0.1:{OTHER}'
    vault(P / 'data', CID, P / 'ws', 'shop', allowed_hosts=[f'127.0.0.1:{API}', entry], hosts_without_certificate_check=[entry] if marked else [], approved_hooks=hooks,
          captures_confirmed_by_user=[capture_yes('/login', 'login_token')],
          environments={'dev': {'policy': {'mcp': 'allow', 'chat': 'allow'}, 'secrets': {'token': make_profile.SECRET, 'session': '', 'pin': make_profile.PIN}}})
    put(P / 'llm-script.json', {'try it': [
        {'calls': [['set_environment_variable', {'collection': 'shop', 'environment': 'dev', 'key': 'fresh', 'value': STAGED}]]},
        {'calls': [['send_request', {'path': 'shop/staged', 'environment': 'dev'}]]}, {'text': 'Done.'}]})
    return P


def arrived(P, path):
    file = P / 'api.jsonl'; rows = [json.loads(line) for line in file.read_text(encoding='utf8').splitlines()] if file.exists() else []
    return [{**row, 'headers': {name.lower(): value for name, value in row['headers'].items()}} for row in rows if row['path'] == path]


def run(P, work, expect):
    def act(*steps): time.sleep(1.2); subprocess.run([sys.executable, HERE / 'act.py', P, *(AT.get(step, step) for step in steps)], check=True, stdout=subprocess.DEVNULL)
    app = subprocess.Popen([sys.executable, HERE / 'app_daemon.py', P])
    try: act('w:2500'); work(act)
    finally: (P / 'stop').touch(); app.wait(40)
    # The staged value is in the script of the provider, so it is no part of the scan.
    scan = subprocess.run([sys.executable, HERE / 'secret_scan.py', P, IMPORTED, 'captured-token-'], capture_output=True, text=True).stdout; print(scan.strip())
    expect('fewer stops: no secret anywhere', scan.strip().endswith(' 0 hits')); expect('fewer stops: no panic', 'panicked' not in (P / 'app.log').read_text(errors='replace'))


def check(folder, expect):
    folder = pathlib.Path(folder).resolve(); P = make(folder / 'one', marked=False)
    # The vault knows an environment by its name in lower case.
    secrets = lambda P, environment='dev': read_vaults(P / 'data')[CID]['environments'].get(environment, {}).get('secrets', {})

    def one(act):
        agent = Agent(P); dev = P / 'ws/shop/environments/dev.env.json'; before = dev.read_bytes()
        def asked(tool, *shot, **args):
            out = []; asking = threading.Thread(target=lambda: out.append(agent.call(tool, **args))); asking.start(); act(*shot, *ALLOW); asking.join(90); return ''.join(out)
        act(AT['chat field'], 't:try it', AT['chat send'], 'w:5000', 's:staged-and-sent')
        expect('the chat sends with a variable it staged', [row['headers'].get('x-staged') for row in arrived(P, '/staged')] == [STAGED])
        expect('which is written nowhere', dev.read_bytes() == before and 'fresh' not in secrets(P))

        answer = agent.call('send_request', path='shop/open', environment='dev')
        expect('an agent reads the output of a hook with the switch, secrets by name', 'open {{token}}' in answer and make_profile.SECRET not in answer)
        answer = agent.call('send_request', path='shop/closed', environment='dev')
        expect('and nothing of one without', 'withheld' in answer and 'closed {{token}}' not in answer)

        edit = {'method': 'POST', 'headers': [{'key': 'X-Edited', 'value': 'yes'}], 'body': {'type': 'raw', 'content_type': 'application/json', 'text': '{"edited": true}'}}
        asked('save_request', path='shop/login', request=edit); answer = agent.call('send_request', path='shop/login', environment='dev')
        expect('a confirmed capture goes on after an edit of body and headers', arrived(P, '/login')[-1]['headers'].get('x-edited') == 'yes' and secrets(P).get('login_token', '').startswith('captured-token-') and 'has not confirmed' not in answer)
        asked('save_request', path='shop/login', request={'captures': [{**CAPTURE, 'into': 'other_token'}]}); answer = agent.call('send_request', path='shop/login', environment='dev')
        expect('one into another variable waits', 'has not confirmed' in answer and 'other_token' not in secrets(P))

        answer = agent.call('send_request', path='shop/unchecked', environment='dev')
        expect('no secret of an agent goes to a server without a certificate check', "does not check the server's certificate" in answer)

        rows = [{'key': 'api_key', 'value': IMPORTED, 'enabled': True}, {'key': 'pin2', 'value': SHORT, 'enabled': True}]
        text = json.dumps({'name': 'Staging', '_postman_variable_scope': 'environment', 'values': rows})
        answer = asked('import_collection', 's:environment-question', text=text, collection='shop'); file = P / 'ws/shop/environments/Staging.env.json'
        expect('a Postman environment is imported, values in the vault only', secrets(P, 'staging') =={'api_key': IMPORTED} and file.exists() and IMPORTED not in file.read_text(encoding='utf8') + answer)
        expect('a value too short for a secret is left out and named', 'pin2' in answer and SHORT not in answer)
    run(P, one, expect)

    Q = make(folder / 'marked', marked=True)

    def marked(act):
        answer = Agent(Q).call('send_request', path='shop/unchecked', environment='dev')
        expect('with the mark of the user it does', 'Denied' not in answer and 'Blocked' not in answer and make_profile.SECRET not in answer)
    run(Q, marked, expect)


if __name__ == '__main__':
    failed = []
    def expect(name, ok): print('ok   ' if ok else 'FAIL ', name); failed.extend([] if ok else [name])
    folder = pathlib.Path(sys.argv[1]).resolve()
    if folder.exists() and any(folder.iterdir()) and not (folder / 'one').exists(): raise SystemExit(f'{folder} is not an empty folder')
    check(folder, expect); sys.exit(bool(failed))
