"""python check_agent_approval_defaults.py <empty folder>: Settings > Permissions. A new profile is relaxed: a request an agent wrote
stores what it captures, a hook it wrote runs, another value of a secret, a secret that goes, a scheduled check and another address of a request need no answer, and all of it is
listed in Approvals as allowed by the setting; one row is revoked with the mouse and waits then. A host nobody allowed stays blocked. With the
preset Strict, chosen with the mouse, everything waits again; a strict profile starts that way. Called by check_flows.py."""
import json, pathlib, subprocess, sys, time
import make_profile
from local_servers import OTHER
from mcp_client import Agent
from profile_store import KINDS, read_vaults, unprotect
HERE = pathlib.Path(__file__).resolve().parent
# Positions in the 1500 x 1000 window with the chat closed; `c:ctrl+188` opens Settings. The number beside the bell moves it to the left.
AT = {'approvals': '1290,19', 'approvals with a number': '1267,19', 'revoke captures': '1429,287', 'settings permissions': '418,386', 'strict': '1280,271'}
NEW = 'rotated-e2e-value-6120'
CAPTURE = {'from': 'body', 'path': '$.access_token', 'into': 'session'}


def run(P, work, expect, name):
    def act(*steps): time.sleep(1.2); subprocess.run([sys.executable, HERE / 'act.py', P, *(AT.get(step, step) for step in steps)], check=True, stdout=subprocess.DEVNULL)
    app = subprocess.Popen([sys.executable, HERE / 'app_daemon.py', P])
    try: act('w:2500'); work(act, Agent(P))
    finally: (P / 'stop').touch(); app.wait(40)
    scan = subprocess.run([sys.executable, HERE / 'secret_scan.py', P, NEW, 'captured-token-'], capture_output=True, text=True).stdout; print(scan.strip())
    expect(f'{name}: no secret anywhere', scan.strip().endswith(' 0 hits')); expect(f'{name}: no panic', 'panicked' not in (P / 'app.log').read_text(errors='replace'))


def secrets(P): return read_vaults(P / 'data')[make_profile.CID]['environments']['dev']['secrets']
def login(agent, at): return agent.call('save_request', path=at, request={'method': 'POST', 'url': '{{base}}/login', 'captures': [CAPTURE]})
def arrived(P, path): return [row for row in map(json.loads, (P / 'api.jsonl').read_text(encoding='utf8').splitlines()) if row['path'] == path]


def check(folder, expect):
    folder = pathlib.Path(folder).resolve(); P, Q = folder / 'relaxed', folder / 'strict'
    make_profile.make(P, policy={}, strict=False)

    def relaxed(act, agent):
        login(agent, 'shop/auth/by-agent'); answer = agent.call('send_request', path='shop/auth/by-agent', environment='dev')
        stored = secrets(P).get('session', '')
        expect('relaxed: a capture an agent wrote is stored without a stop', stored.startswith('captured-token-') and stored not in answer and 'has not confirmed' not in answer)
        agent.call('save_request', path='shop/hooked', request={'method': 'GET', 'url': '{{base}}/hooked', 'hooks': {'before': "request.headers.set('X-By-Hook', 'yes')\n"}})
        agent.call('send_request', path='shop/hooked', environment='dev')
        expect('relaxed: a hook an agent wrote runs', [{k.lower(): v for k, v in row['headers'].items()}.get('x-by-hook') for row in arrived(P, '/hooked')] == ['yes'])
        agent.call('set_environment_variable', collection='shop', environment='dev', key='token', value=NEW)
        expect('relaxed: a secret gets another value', secrets(P)['token'] == NEW)
        agent.call('set_variables', collection='shop', environment='dev', variables=[{'key': 'pin', 'remove': True}])
        expect('relaxed: a secret is removed', 'pin' not in secrets(P))
        waits = lambda: json.loads(agent.call('list_scheduled_checks', collection='shop'))['checks'][0]['state']
        told = json.loads(agent.call('save_scheduled_check', path='shop/orders', every_minutes=60, environment='dev'))
        expect('relaxed: a check of an agent starts', told['needs_approval'] is False and waits() == 'approved')
        gone = json.loads(agent.call('delete_entry', kind='check', path='shop/orders'))
        agent.call('restore_item', trash_id=gone['trash_id'])
        expect('relaxed: a deleted check comes back from the trash', waits() == 'approved')
        agent.call('delete_entry', kind='check', path='shop/orders')
        agent.call('save_request', path='shop/metrics', request={'url': f'http://127.0.0.1:{OTHER}/metrics', 'headers': [{'key': 'X-Key', 'value': '{{token}}'}]})
        expect('relaxed: a request goes elsewhere, but no secret does', 'Blocked' in agent.call('send_request', path='shop/metrics', environment='dev'))
        act('approvals', 'w:2500', 's:allowed-by-setting', 'revoke captures', 'w:2000', 's:revoked')
        answer = agent.call('send_request', path='shop/auth/by-agent', environment='dev')
        expect('relaxed: after "Revoke" it waits', 'has not confirmed' in answer and secrets(P)['session'] == stored)
        act('c:ctrl+188', 'w:900', 'settings permissions', 'w:700', 's:settings-relaxed', 'wh:900,600,20', 'w:700', 's:settings-relaxed-below', 'wh:900,600,-20', 'w:500', 'strict', 'w:900', 's:settings-strict', 'k:27', 'w:500')
        chosen = json.loads(unprotect((P / 'data/vault/agent-approvals.dat').read_bytes()))['approvals']
        permissions = json.loads((P / 'data/ui-prefs.json').read_text(encoding='utf8'))['mcp_permissions']
        expect('the preset Strict sets every kind', chosen == {kind: 'ask' for kind in KINDS})
        expect('and MCP permissions and the chat', (permissions['write'], permissions['delete']) == ('ask', 'deny') and json.loads((P / 'data/chat-preferences.json').read_text())['review_changes'] is True)
        expect('a hook that was only allowed by the setting waits now', 'waiting for your review' in agent.call('send_request', path='shop/hooked', environment='dev') and len(arrived(P, '/hooked')) == 1)
        # Approvals is still open behind Settings.
        act('w:2000', 's:after-strict')
    run(P, relaxed, expect, 'relaxed')

    # Writes are allowed here, so that nothing but the capture can stop.
    make_profile.make(Q, {'mcp_permissions': {'read': 'allow', 'write': 'allow', 'send': 'allow', 'delete': 'deny'}}, policy={})

    def strict(act, agent):
        login(agent, 'shop/auth/by-agent'); answer = agent.call('send_request', path='shop/auth/by-agent', environment='dev')
        expect('strict: a capture an agent wrote waits', 'has not confirmed' in answer and secrets(Q).get('session') == '')
        act('approvals with a number', 'w:2000', 's:strict-waiting')
    run(Q, strict, expect, 'strict')


if __name__ == '__main__':
    failed = []
    def expect(name, ok): print('ok   ' if ok else 'FAIL ', name); failed.extend([] if ok else [name])
    folder = pathlib.Path(sys.argv[1]).resolve()
    if folder.exists() and any(folder.iterdir()) and not (folder / 'relaxed').exists(): raise SystemExit(f'{folder} is not an empty folder')
    check(folder, expect); sys.exit(bool(failed))