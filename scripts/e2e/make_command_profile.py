"""python make_command_profile.py <profile>: make_profile.py, and `token-tool.py`, a stand-in for `az account get-access-token`: each run
prints another token, which `token(n)` calculates here again, so that no file has one. The request `guarded` sends it in X-Key.
`define` puts the command into the vault as the app does; without it the variable is an ordinary one."""
import hashlib, json, pathlib, sys
import make_profile
from local_servers import API
from profile_store import put, vault

TOOL = '''"""Prints a token: another one each time."""
import hashlib, json, pathlib, sys
runs = pathlib.Path(__file__).with_name('token-runs.txt')
with open(runs, 'a') as f: f.write('run\\n')
if 'fail' in sys.argv: sys.exit('ERROR: Please run "az login" to set up an account.')
print(json.dumps({'accessToken': 'cmd-' + hashlib.sha256(f"run {len(runs.read_text().splitlines())}".encode()).hexdigest()[:36], 'tokenType': 'Bearer'}))
'''


def token(run): return 'cmd-' + hashlib.sha256(f'run {run}'.encode()).hexdigest()[:36]
def runs(profile): file = pathlib.Path(profile) / 'token-runs.txt'; return len(file.read_text().splitlines()) if file.exists() else 0


def command(profile, *more):
    return {'program': sys.executable, 'resolved': sys.executable, 'arguments': [str(profile / 'token-tool.py'), *more], 'working_folder': None, 'take': {'json_path': '$.accessToken'}, 'keep_minutes': 50, 'time_limit_seconds': 30, 'refresh_on': [401], 'pinned': {}}


def make(profile, define=(), **prefs):
    """`define`: variables with a command in the vault, as {name: more arguments}. `api_key` is one that is not set here."""
    profile = pathlib.Path(profile).resolve(); define = dict(define)
    make_profile.make(profile, {'open_tabs': ['shop/guarded'], 'active_tab': 'shop/guarded', **prefs})
    (profile / 'token-tool.py').write_text(TOOL, encoding='utf8')
    ws = profile / 'ws'
    put(ws / 'shop/guarded.req.json', {'method': 'GET', 'url': '{{base}}/guarded', 'headers': [{'key': 'X-Key', 'value': '{{azure}}'}]})
    put(ws / 'shop/unset.req.json', {'method': 'GET', 'url': '{{base}}/guarded', 'headers': [{'key': 'X-Key', 'value': '{{api_key}}'}]})
    secret = lambda name: {'key': name, 'value': '', 'secret': True, 'enabled': True}
    rows = [{'key': 'base', 'value': f'http://127.0.0.1:{API}'}, secret('token'), {**secret('azure'), **({'source': 'command'} if 'azure' in define else {})}, {**secret('api_key'), 'source': 'command'}]
    put(ws / 'shop/environments/dev.env.json', {'name': 'dev', 'variables': rows})
    trusted = {'secrets': {'token': make_profile.SECRET, 'azure': '', 'api_key': ''}, 'commands': {name: command(profile, *more) for name, more in define.items()}}
    vault(profile / 'data', make_profile.CID, ws, 'shop', allowed_hosts=[f'127.0.0.1:{API}'], environments={'dev': {'policy': {'mcp': 'allow'}, **trusted}})
    return profile


if __name__ == '__main__': make(sys.argv[1], {'azure': sys.argv[2:]} if len(sys.argv) > 2 else ())