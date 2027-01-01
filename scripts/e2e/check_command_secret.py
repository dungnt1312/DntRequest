"""python check_command_secret.py <empty folder>: a variable that gets its value from a command (make_command_profile.py). The command is typed,
tested and saved in the settings of the collection, an agent sends with it, a 401 gives one new value, one second request and one log row; after a restart the
app still hides the token that a server gives back; then a command that fails. No token is in the log, an answer or any file. Called by check_flows.py. E2E_SHOTS = where the pictures go."""
import hashlib, json, os, pathlib, sqlite3, subprocess, sys, time
import make_command_profile as profile
from make_profile import CID
from mcp_client import Agent
from profile_store import read_vaults
HERE = pathlib.Path(__file__).resolve().parent
# Positions in the 1500 x 1000 window without the chat.
AT = {'collection': 'r:60,158', 'its settings': '96,176', 'type of azure': '873,309', 'command': '919,379', 'program': '890,354', 'add argument': '718,388',
      'json path': '842,488', 'json path field': '1100,488', 'test': '1304,701', 'save after a test': '1395,753', 'edit azure': '1413,309', 'request tab': '330,57',
      'unset': '103,818', 'test of a failing one': '1304,759', 'monitor': '1232,19', 'retried row': '760,493'}


def rows_of(P):
    file = next((P / 'data').rglob('*.sqlite'))
    with sqlite3.connect(f'file:{file.as_posix()}?mode=ro', uri=True) as db:
        return db.execute("SELECT status, outcome, retried, error FROM request_log WHERE item_path = 'shop/guarded' ORDER BY id").fetchall()


def sent(P):  # the token of each request that arrived
    return [json.loads(line)['headers'].get('x-key') for line in (P / 'api.jsonl').read_text(encoding='utf8').splitlines()]


def run(P, work):
    def act(*steps): time.sleep(.6); subprocess.run([sys.executable, HERE / 'act.py', P, *(AT.get(step, step) for step in steps)], check=True, stdout=subprocess.DEVNULL)
    app = subprocess.Popen([sys.executable, HERE / 'app_daemon.py', P])
    try: act('w:3000'); work(act)
    finally: (P / 'stop').touch(); app.wait(40)


def no_token_anywhere(P, expect, name):
    tokens = [profile.token(n) for n in range(1, 12)]
    scan = subprocess.run([sys.executable, HERE / 'secret_scan.py', P, *tokens], capture_output=True, text=True).stdout; print(scan.strip())
    expect(name, scan.strip().endswith(' 0 hits')); expect('no panic', 'panicked' not in (P / 'app.log').read_text(errors='replace'))


def check(folder, expect):
    P = profile.make(pathlib.Path(folder) / 'works', mcp_permissions={'read': 'allow', 'write': 'allow', 'send': 'allow', 'delete': 'deny'})
    saved = lambda: read_vaults(P / 'data')[CID]['environments']['dev'].get('commands', {})

    def works(act):
        act('collection', 'w:700', 'its settings', 'w:1500', 'type of azure', 'w:600', 'command', 'w:700', 's:command-not-set')
        act('program', f't:{sys.executable}', 'add argument', 'w:400', f't:{P / "token-tool.py"}', 'json path', 'w:300', 'json path field', 't:$.accessToken', 'test', 'w:4000', 's:test-result')
        expect('"Test" runs the command and saves nothing', profile.runs(P) == 1 and not saved())
        act('save after a test', 'w:2500', 's:command-saved')
        expect('"Save command" puts it into the vault only', saved().get('azure', {}).get('arguments') == [str(P / 'token-tool.py')] and 'token-tool' not in (P / 'ws/shop/environments/dev.env.json').read_text())
        agent = Agent(P)
        seen = {v['key']: v for v in json.loads(agent.call('read_environment', collection='shop', environment='dev'))['variables']}
        expect('an agent sees that it is a command, no more', seen['azure'] == {'key': 'azure', 'secret': True, 'enabled': True, 'source': 'command', 'set_on_this_computer': True} and seen['api_key']['set_on_this_computer'] is False)
        expect('an agent cannot change it', 'only the user can change that' in agent.call('set_environment_variable', collection='shop', environment='dev', key='azure', value='value-of-the-agent'))
        answer = agent.call('send_request', path='shop/guarded')
        expect('the request is sent with the token, the answer shows its name', sent(P)[-1] == profile.token(2) and '{{azure}}' in answer)
        before = len(sent(P)); (P / 'refused-keys.txt').write_text(hashlib.sha256(profile.token(2).encode()).hexdigest())
        agent.call('send_request', path='shop/guarded')
        expect('a 401 gives one refresh and one retry', profile.runs(P) == 3 and sent(P)[before:] == [profile.token(2), profile.token(3)])
        time.sleep(1); rows = rows_of(P)
        expect('and one log row', len(rows) == 2 and rows[1][:3] == (200, 'ok', 'retried after refreshing azure'))
        expect('a command that is not set sends nothing', 'it is not set on this computer' in agent.call('send_request', path='shop/unset') and len(sent(P)) == before + 2)
        act('unset', 'w:1200', 'c:ctrl+13', 'w:2500', 's:panel-not-set', 'monitor', 'w:2000', 'retried row', 'w:1200', 's:monitor-retried')
        agent.call('send_request', collection='shop', environment='dev', request={'method': 'POST', 'url': '{{base}}/notes', 'body': {'type': 'raw', 'content_type': 'text/plain', 'text': '{{azure}}'}})
        expect('an allowed server has the token now', json.loads((P / 'api.jsonl').read_text(encoding='utf8').splitlines()[-1])['body'] == profile.token(3))

    def restarted(act):
        answer = Agent(P).call('send_request', collection='shop', environment='dev', request={'method': 'GET', 'url': '{{base}}/notes'})
        expect('after a restart the token in an answer still shows its name', '\\"note\\": \\"{{azure}}' in answer and profile.token(3) not in answer)
        expect('and the command did not run for that', profile.runs(P) == 3)
        time.sleep(1)
        with sqlite3.connect(f'file:{next((P / "data").rglob("*.sqlite")).as_posix()}?mode=ro', uri=True) as db: bodies = [str(row[0]) for row in db.execute('SELECT response_body FROM request_log ORDER BY id DESC LIMIT 1')]
        expect('nor is it in the log', len(bodies) == 1 and '{{azure}}' in bodies[0])
    run(P, works); run(P, restarted); no_token_anywhere(P, expect, 'no token of the command in the log, an answer or a file')

    P = profile.make(pathlib.Path(folder) / 'fails', {'azure': ['fail']})

    def fails(act):
        act('c:ctrl+13', 'w:4000', 's:panel-command-failed')
        agent = Agent(P); answer = agent.call('send_request', path='shop/guarded')
        expect('an agent is not told what the command said', "Couldn't get \"azure\": the command failed" in answer and 'az login' not in answer)
        act('collection', 'w:700', 'its settings', 'w:1500', 's:environment', 'edit azure', 'w:800', 'test of a failing one', 'w:4000', 's:test-failed')
        time.sleep(1); rows = rows_of(P)
        expect('nor is the log', len(rows) == 2 and all(row[3] == "Couldn't get \"azure\": the command failed" for row in rows) and not (P / 'api.jsonl').exists())
    run(P, fails); no_token_anywhere(P, expect, 'nothing of a failed command either')


if __name__ == '__main__':
    failed = []
    def expect(name, ok): print('ok   ' if ok else 'FAIL ', name); failed.extend([] if ok else [name])
    folder = pathlib.Path(sys.argv[1]).resolve()
    if folder.exists() and any(folder.iterdir()) and not (folder / 'works').exists(): raise SystemExit(f'{folder} is not an empty folder')
    check(folder, expect); sys.exit(bool(failed))