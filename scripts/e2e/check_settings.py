"""python check_settings.py <empty folder>: Settings saves itself. A number is stored on Enter, when its field is left by a press beside it, by
another section or by closing; one out of range is not, and Esc takes back what is typed. The key of the AI chat goes when the base URL names
another server and comes back with its own; one typed beside a refused base URL waits for the corrected one. A preset, one permission and the switch of the chat are stored at once; another port
starts the MCP server there, a refused one leaves it alone. MCP connections: add, switch off, rename, remove, edit as JSON. A host leaves
Certificates. It works in the smallest window and beside the chat, where the sections are icons. Called by check_flows.py. (While the session is locked the pictures are black.)"""
import base64, json, pathlib, subprocess, sys, time, urllib.error
import make_profile
from local_servers import LLM
from mcp_client import Agent, FIRST_PORT, PORT
from profile_store import KINDS, STRICT_MCP, put, unprotect
HERE = pathlib.Path(__file__).resolve().parent
OTHER_PORT = FIRST_PORT + 9
# Positions in the 1500 x 1000 window with the chat closed: the frame is 1040 x 680 with its corner at 350, 180.
AT = {'open': 'c:ctrl+188', 'beside': '700,800', 'close': '1366,206', 'all': 'c:ctrl+65', 'enter': 'k:13', 'esc': 'k:27',
      'Appearance': '418,232', 'Storage': '418,322', 'Permissions': '418,386', 'AI chat': '418,416', 'MCP server': '418,446', 'MCP connections': '418,476', 'Certificates': '418,540',
      'large': '1266,271', 'days': '1290,318', 'megabytes': '1290,364', 'base url': '1200,271', 'model': '1200,318', 'key below refused': '1180,387', 'model below refused': '1200,341', 'port': '1310,318',
      'relaxed': '1222,271', 'strict': '1280,271', 'custom': '1335,271', 'read denied': '1343,358', 'change denied below the note': '1343,428',
      # Tables: the buttons above them, the first row, and in it the switch and the button at the end. Of an opened server: its buttons and fields.
      'add': '1310,263', 'json': '1190,263', 'first row': '620,345', 'switch': '1248,345', 'row end': '1351,345', 'edit server': '1228,263', 'remove server': '1330,263',
      'name': '900,323', 'command': '900,423', 'save': '1290,690', 'editor': '900,450', 'save json': '1290,703', 'save again': '1290,720',
      # In the smallest window, and in one of 1200 x 700 beside the chat: the sections are icons there.
      'small certificates': '298,363', 'small row end': '706,225', 'icon certificates': '298,369', 'icon row end': '729,231'}


def check(folder, expect):
    P = pathlib.Path(folder).resolve(); make_profile.make(P, policy={}, strict=False); data = P / 'data'
    put(data / 'certificates.json', [{'host': host, 'ca_file': 'C:/none/ca.pem', 'cert_file': '', 'key_file': ''} for host in ('a.test', 'b.test', 'c.test', 'd.test')])
    def hosts(): return [c['host'] for c in json.loads((data / 'certificates.json').read_text(encoding='utf8'))]
    def servers(): file = data / 'mcp-servers.json'; return [(s['name'], s['enabled']) for s in json.loads(file.read_text(encoding='utf8'))] if file.exists() else []
    def act(*steps): time.sleep(.5); subprocess.run([sys.executable, HERE / 'act.py', P, *(AT.get(step, step) for step in steps), 'w:700'], check=True, stdout=subprocess.DEVNULL)
    def prefs(name): return json.loads((data / 'ui-prefs.json').read_text(encoding='utf8')).get(name)
    def provider():
        stored = json.loads((data / 'llm-settings.json').read_text(encoding='utf8')); key = base64.b64decode(stored.get('api_key_protected') or '')
        return stored['base_url'], stored['model'], unprotect(key).decode() if key else ''
    def approvals(): return json.loads(unprotect((data / 'vault/agent-approvals.dat').read_bytes()))['approvals']
    def answers(port):
        try: return bool(Agent(P, port=port).post('tools/list', {}))
        except urllib.error.URLError: return False
    app = subprocess.Popen([sys.executable, HERE / 'app_daemon.py', P])
    try:
        act('w:2500', 'active:1', 'open', 'w:900', 'large', 's:settings-appearance'); expect('the font size is stored at once', abs(prefs('font_scale') - 1.1) < .01)
        act('1190,271'); expect('and back', prefs('font_scale') == 1.0)
        act('Storage', 'w:500', 'days', 'all', 't:45', 'enter'); expect('Enter stores a number', prefs('log_retention_days') == 45)
        act('all', 't:0', 'beside', 's:settings-refused'); expect('one out of range is not stored', prefs('log_retention_days') == 45)
        act('days', 'all', 't:50', 'beside'); expect('a press beside the field stores it', prefs('log_retention_days') == 50)
        act('days', 'all', 't:60', 'esc', 'beside'); expect('Esc takes back what was typed', prefs('log_retention_days') == 50)
        act('megabytes', 'all', 't:700', 'AI chat', 's:settings-ai-chat'); expect('another section stores it', prefs('log_max_mb') == 700)

        here, key = f'http://127.0.0.1:{LLM}', 'sk-e2e-provider-key'
        act('model', 'all', 't:other-model', 'enter'); expect('the model is stored, with its key', provider() == (f'{here}/v1', 'other-model', key))
        act('base url', 'all', 't:nonsense', 'enter', 's:settings-url-refused'); expect('no address is not stored', provider()[0] == f'{here}/v1')
        act('all', f't:{here}/v2', 'enter'); expect('another path keeps the key', provider() == (f'{here}/v2', 'other-model', key))
        act('all', 't:https://api.b.test/v1', 'enter', 's:settings-key-cleared'); expect('another server does not get the key', provider() == ('https://api.b.test/v1', 'other-model', ''))
        act('all', f't:{here}/v1', 'enter'); expect('it comes back with its own', provider() == (f'{here}/v1', 'other-model', key))

        late = 'sk-e2e-key-of-b'
        act('base url', 'all', 't:api.b.test/v1', 'enter', 'key below refused', 'all', f't:{late}', 'enter', 's:settings-key-waits'); expect('a key typed beside a refused address is not stored', provider() == (f'{here}/v1', 'other-model', key))
        act('model below refused', 'all', 't:third-model', 'enter', 'beside'); expect('nor with the model', provider() == (f'{here}/v1', 'third-model', key))
        act('base url', 'all', 't:https://api.b.test/v1', 'enter'); expect('it is stored together with the corrected one', provider() == ('https://api.b.test/v1', 'third-model', late))
        act('all', f't:{here}/v1', 'enter'); expect('the old server gets its own key, not that one', provider() == (f'{here}/v1', 'third-model', key))
        act('all', 't:api.b.test/v1', 'enter', 'key below refused', 'all', f't:{late}', 'base url', 'esc', 'beside', 'model', 'enter'); expect('Esc in the address takes the waiting key back too', provider() == (f'{here}/v1', 'third-model', key))

        act('Permissions', 'w:500', 'strict', 's:settings-strict'); expect('Strict is stored', approvals() == {kind: 'ask' for kind in KINDS} and prefs('mcp_permissions') == STRICT_MCP)
        act('custom', 's:settings-custom-pressed'); expect('Custom cannot be chosen', prefs('mcp_permissions') == STRICT_MCP and approvals() == {kind: 'ask' for kind in KINDS})
        act('read denied', 's:settings-custom'); expect('one permission is stored', prefs('mcp_permissions') == {**STRICT_MCP, 'read': 'deny'})
        act('relaxed', 's:settings-read-kept'); expect('a preset does not loosen Read', prefs('mcp_permissions') == {'read': 'deny', 'write': 'allow', 'send': 'allow', 'delete': 'allow'} and set(approvals().values()) == {'allow'})
        act('change denied below the note', 's:settings-change-denied'); expect('Change is denied', prefs('mcp_permissions')['write'] == 'deny')
        act('strict', 's:settings-stricter'); expect('Strict does not loosen a Deny', prefs('mcp_permissions') == {'read': 'deny', 'write': 'deny', 'send': 'allow', 'delete': 'deny'})
        act('relaxed'); expect('Relaxed lifts it', prefs('mcp_permissions') == {'read': 'deny', 'write': 'allow', 'send': 'allow', 'delete': 'allow'})
        expect('nor does it leave the chat out', json.loads((data / 'chat-preferences.json').read_text())['review_changes'] is False)

        act('MCP server', 'w:500', 'port', 'all', 't:80', 'enter', 's:settings-port-refused'); expect('a refused port changes nothing', prefs('mcp_server_port') == PORT and answers(PORT))
        act('all', f't:{OTHER_PORT}', 'beside', 'w:800', 's:settings-port'); expect('another one moves the server', prefs('mcp_server_port') == OTHER_PORT and answers(OTHER_PORT) and not answers(PORT))
        act('MCP connections', 'w:500', 's:settings-no-servers', 'add', 'w:400', 'name', 't:files', 'command', 't:no-such-program', 's:settings-server-form', 'save', 's:settings-server'); expect('a server is added', servers() == [('files', True)])
        act('edit server', 'w:400', 'name', 'all', 't:papers', 'save'); expect('and renamed', servers() == [('papers', True)])
        act('605,263', 'w:400', 's:settings-servers', 'switch'); expect('Back shows the table, where it is switched off', servers() == [('papers', False)])
        act('first row', 'w:400', 'remove server', 's:settings-remove-asked'); expect('Remove asks once more', servers() == [('papers', False)])
        act('remove server'); expect('then it is gone', servers() == [])
        act('add', 'w:400', 'name', 't:files', 'command', 't:no-such-program', 'save', '605,263', 'w:300', 'json', 'w:500', 'editor', 'all', 'k:46', 't:5', 's:settings-json', 'save json', 's:settings-json-refused')
        expect('a list that is none is not stored', servers() == [('files', True)])
        act('editor', 'all', 'k:46', 't:[]', 'save again'); expect('an empty one is', servers() == [])
        act('Certificates', 'w:500', 's:settings-certificates', 'row end'); expect('a host is removed', hosts() == ['b.test', 'c.test', 'd.test'])
        act('add', 'w:400', 's:settings-certificate-form')

        act('605,263', 'z:776,560', 'w:900', '298,174', 'w:400', 'small certificates', 'w:500', 's:settings-small', 'small row end'); expect('it works in the smallest window', hosts() == ['c.test', 'd.test'])
        act('esc', 'w:400', 'c:ctrl+76', 'z:1200,700', 'w:900', 'open', 'w:900', 'icon certificates', 'w:500', 's:settings-icons', 'icon row end'); expect('and beside the chat', hosts() == ['d.test'])
        act('esc', 'w:400', 'c:ctrl+76', 'w:400', 'open')
        act('z:1500,1000', 'w:900', 'Storage', 'w:500', 'days', 'all', 't:55', 'close'); expect('closing stores what is typed', prefs('log_retention_days') == 55)
        act('s:settings-closed')
    finally: (P / 'stop').touch(); app.wait(40)
    scan = subprocess.run([sys.executable, HERE / 'secret_scan.py', P, late], capture_output=True, text=True).stdout; print(scan.strip())
    expect('settings: no secret anywhere', scan.strip().endswith(' 0 hits')); expect('settings: no panic', 'panicked' not in (P / 'app.log').read_text(errors='replace'))


if __name__ == '__main__':
    failed = []
    def expect(name, ok): print('ok   ' if ok else 'FAIL ', name, flush=True); failed.extend([] if ok else [name])
    check(sys.argv[1], expect); sys.exit(bool(failed))