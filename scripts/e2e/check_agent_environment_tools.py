"""python check_agent_environment_tools.py <empty folder>: the debug app off-screen with every permission of MCP agents on Allow; a real
MCP client makes, copies and renames environments, removes a secret, proposes a scheduled check and deletes an environment. What is new
asks nobody; another default, another name, a secret that goes and an environment that goes ask all the same, and a check stays paused.
Called by check_flows.py."""
import json, pathlib, subprocess, sys, threading, time
import make_profile
from local_servers import API
from mcp_client import Agent
HERE = pathlib.Path(__file__).resolve().parent
# Keys count only after a pause of a second with the question on screen, and Enter some time after the choice.
ALLOW, DENY = ('w:900', 'k:9', 'w:700', 'k:13'), ('w:900', 'k:27')


def check(folder, expect):
    P = pathlib.Path(folder).resolve(); make_profile.make(P, {'mcp_permissions': dict.fromkeys(('read', 'write', 'send', 'delete'), 'allow')}, policy={}); ws = P / 'ws'
    def act(*steps): time.sleep(1.2); subprocess.run([sys.executable, HERE / 'act.py', P, *steps], check=True, stdout=subprocess.DEVNULL)
    def asked(tool, keys, **args):
        out = []; t = threading.Thread(target=lambda: out.append(agent.call(tool, **args))); t.start(); time.sleep(1.5)
        if out: return 'nobody was asked: ' + out[0]
        act(*keys); t.join(90); return out[0] if out else ''
    def quick(tool, **args):
        start = time.time(); answer = agent.call(tool, **args); return answer if time.time() - start < 20 else 'took so long that somebody was asked'
    def settings(collection): return json.loads((ws / collection / 'collection.json').read_text(encoding='utf8'))
    def environment(name): return ws / 'shop/environments' / f'{name}.env.json'
    def variables(name): return {row['key']: row for row in json.loads(environment(name).read_text(encoding='utf8'))['variables']}
    app = subprocess.Popen([sys.executable, HERE / 'app_daemon.py', P])
    try:
        act('w:1500'); agent = Agent(P)
        # R11
        listed = json.loads(quick('list_environments', collection='shop'))
        expect('an agent reads where it may send', listed['may_send'] == {'dev': 'allow'} and listed['allowed_hosts'] == [f'127.0.0.1:{API}'])
        # W2
        quick('create_folder', path='fresh')
        quick('set_variables', collection='fresh', environment='first', variables=[{'key': 'base', 'value': 'https://fresh.test', 'secret': False}])
        expect('the first environment of a collection is its default', settings('fresh').get('default_environment') == 'first')
        # W3
        told = quick('save_environment', collection='shop', name='stage', copy_from='dev')
        send = quick('send_request', path='shop/orders', environment='stage')
        expect('a copy asks nobody and has no secret', environment('stage').exists() and {'base', 'token'} <= set(variables('stage')) and make_profile.SECRET not in told + send)
        expect('another default is asked about', 'refused by the user' in asked('save_environment', ('w:500', 's:agent-default', *DENY), collection='shop', name='stage', default=True) and settings('shop')['default_environment'] == 'dev')
        expect('a yes changes it', 'refused' not in asked('save_environment', ALLOW, collection='shop', name='stage', default=True) and settings('shop')['default_environment'] == 'stage')
        asked('save_environment', ('w:500', 's:agent-rename', *ALLOW), collection='shop', name='stage', rename_to='staging')
        expect('a rename takes the default along', environment('staging').exists() and not environment('stage').exists() and settings('shop')['default_environment'] == 'staging')
        # W4
        gone = {'collection': 'shop', 'environment': 'dev', 'variables': [{'key': 'session', 'remove': True}]}
        expect('a no keeps a secret', 'refused by the user' in asked('set_variables', DENY, **gone) and 'session' in variables('dev'))
        expect('a yes removes it', '"removed": true' in asked('set_variables', ('w:500', 's:agent-remove', *ALLOW), **gone) and 'session' not in variables('dev'))
        # W6, R2
        told = json.loads(quick('save_scheduled_check', path='shop/metrics', every_minutes=1, environment='dev'))
        act('w:4000'); listed = json.loads(quick('list_scheduled_checks', collection='shop'))['checks']
        expect('a check of an agent waits for the user', told['needs_approval'] is True and [row['state'] for row in listed] == ['waiting_for_approval'] and listed[0]['last_scheduled_result'] is None)
        # W13
        expect('the default environment does not go without another', 'new_default' in quick('delete_entry', kind='environment', collection='shop', name='staging'))
        delete = {'kind': 'environment', 'collection': 'shop', 'name': 'dev'}
        expect('a no keeps an environment', 'refused by the user' in asked('delete_entry', ('w:500', 's:agent-delete-environment', *DENY), **delete) and environment('dev').exists())
        expect('a yes deletes it', '"deleted": true' in asked('delete_entry', ALLOW, **delete) and not environment('dev').exists())
        gone = json.loads(quick('delete_entry', kind='check', path='shop/metrics'))
        expect('a check is deleted like a request, to the trash', gone['deleted'] is True and [row['kind'] for row in json.loads(quick('list_trash'))['items']] == ['check'])
        quick('restore_item', trash_id=gone['trash_id'])
        expect('and comes back without an approval', [row['state'] for row in json.loads(quick('list_scheduled_checks', collection='shop'))['checks']] == ['waiting_for_approval'])
    finally: (P / 'stop').touch(); app.wait(40)
    scan = subprocess.run([sys.executable, HERE / 'secret_scan.py', P], capture_output=True, text=True).stdout; print(scan.strip())
    expect('environment tools of agents: no secret anywhere', scan.strip().endswith(' 0 hits'))
    expect('environment tools of agents: no panic', 'panicked' not in (P / 'app.log').read_text(errors='replace'))


if __name__ == '__main__':
    failed = []
    def expect(name, ok): print('ok   ' if ok else 'FAIL ', name); failed.extend([] if ok else [name])
    check(sys.argv[1], expect); sys.exit(bool(failed))
