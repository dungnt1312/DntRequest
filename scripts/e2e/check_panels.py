"""python check_panels.py <empty folder>: the debug app off-screen with three panels: project ws with dev and with staging,
and project billing. Each panel sends to its own host with its own secret and keeps what it captures in its own
environment; agents and the command line have to name what is not clear; a tab moved to another environment loses its
response; everything is back after a restart; no secret is anywhere on disk or in an answer. Called by check_flows.py."""
import json, os, pathlib, sqlite3, subprocess, sys, threading, time
import make_two_panel_profile as profile
from make_profile import SECRET
from local_servers import API, OTHER
from mcp_client import Agent
from profile_store import put
HERE = pathlib.Path(__file__).resolve().parent
# Positions in the 1500 x 1000 window: panel 1 left, panel 2 right above, panel 3 right below, no chat.
AT = {'send 1': '595,128', 'send 2': '1207,128', 'captures 1': '531,191', 'confirm 1': '340,345', 'tab 1 of 1': '310,58', 'tab 2 of 1': '430,58',
      'tab 1 of 2': '925,58', 'tab 2 of 2': '1050,58', 'middle of 2': '1180,300', 'url 1': '500,128'}
END = 'k:35'
ALLOW = ('w:900', 'k:9', 'w:700', 'k:13')


def check(folder, expect):
    P = pathlib.Path(folder).resolve()
    profile.make(P, 'three', tabs=(('shop/sign-in', 'shop/auth/me'), ('shop/sign-in', 'shop/auth/me')))
    put(P / 'ws/shop/sign-in.req.json', {'method': 'POST', 'url': '{{base}}/login', 'auth': {'type': 'bearer', 'token': '{{token}}'}, 'captures': [{'path': '$.access_token', 'into': 'session'}]})
    def act(*steps): time.sleep(.6); subprocess.run([sys.executable, HERE / 'act.py', P, *(AT.get(step, step) for step in steps)], check=True, stdout=subprocess.DEVNULL)
    def start(): return subprocess.Popen([sys.executable, HERE / 'app_daemon.py', P])
    def stop(app): (P / 'stop').touch(); app.wait(40)
    def arrived(path=None):
        file = P / 'api.jsonl'; lines = [json.loads(line) for line in file.read_text(encoding='utf8').splitlines()] if file.exists() else []
        return [line for line in lines if 'port' in line and path in (None, line['path'])]
    def sent_with(path): return {line['port']: {name.lower(): value for name, value in line['headers'].items()}.get('authorization') for line in arrived(path)}
    def panels(): return json.loads((P / 'data/ui-prefs.json').read_text(encoding='utf8'))['panels']
    def saved_response():
        """Whether the active tab has a response: only then "Save response as example" asks for a name, and Enter takes it."""
        folder = P / 'ws/shop'; before = set(folder.rglob('*.examples/*.json'))
        act('c:ctrl+shift+80', 'w:300', 't:Save response as example', 'k:13', 'w:900', 'k:13', 'w:1200')
        made = set(folder.rglob('*.examples/*.json')) - before
        for file in made: file.unlink()  # else the next one could not have its name
        return len(made) == 1

    app = start()
    try:
        act('w:2500', 'captures 1', 'w:500', 's:panels-start')
        # One yes counts for both: it names both addresses.
        act('confirm 1', 'w:900', 's:panels-confirmed', 'send 1', 'w:1500', 'send 2', 'w:1500', 's:panels-signed-in')
        expect('each panel sends to its own host with its own secret', len(arrived()) == 2 and sent_with('/login') == {API: f'Bearer {SECRET}', OTHER: f'Bearer {profile.STAGING_SECRET}'})
        act('tab 2 of 1', 'w:400', 'send 1', 'w:1500', 'tab 2 of 2', 'w:400', 'send 2', 'w:1500', 's:panels-me')
        # The server numbers its tokens: panel 1 was first.
        expect('each capture is in its own environment', sent_with('/me') == {API: 'Bearer captured-token-1-Zq81', OTHER: 'Bearer captured-token-2-Zq81'})

        agent, before = Agent(P), len(arrived())
        refused = agent.call('send_request', path='shop/orders')
        expect('an agent has to name the project', '"project"' in refused and '"ws", "billing"' in refused)
        refused = agent.call('send_request', path='shop/orders', project='ws')
        expect('an agent has to name the environment', 'dev, staging' in refused and '"environment"' in refused)
        expect('and nothing was sent', len(arrived()) == before)
        out = []; call = threading.Thread(target=lambda: out.append(agent.call('send_request', path='shop/orders', project='ws', environment='staging'))); call.start()
        act('w:900', 's:panels-question', *ALLOW); call.join(60)
        expect('a named environment is used, its secret by name only', bool(out) and 'Bearer {{token}}' in out[0] and arrived()[-1]['port'] == OTHER)
        with sqlite3.connect(P / 'data/monitor.sqlite') as log: rows = log.execute('SELECT project, outcome, reason FROM agent_activity ORDER BY id').fetchall()
        expect('refused calls are in the activity log', rows[0] == (None, 'refused', 'project') and rows[1][0] is not None and rows[1][1:] == ('refused', 'environment'))
        run = subprocess.run(['cargo', 'run', '-q', '-p', 'req-app', '--', 'run', 'shop/smoke', '--env', 'dev'], cwd=HERE.parents[1], env=dict(os.environ, REQ_STUDIO_DATA_DIR=str(P / 'data')), capture_output=True, text=True)
        expect('the command line has to name the project', run.returncode == 2 and '--workspace' in run.stdout + run.stderr)

        act('tab 2 of 1', 'w:500', 's:panels-before-move'); had = saved_response()
        x, y = AT['tab 2 of 1'].split(','); act(f"d:{x},{y},{AT['middle of 2']}", 'w:1200', 's:panels-moved')
        expect('a tab moved to another environment loses its response', had and not saved_response() and panels()['panels'][0]['project']['open_tabs'] == ['shop/sign-in'] and panels()['focused'] == 2 and panels()['panels'][1]['project']['active_tab'] == 'shop/auth/me')
        act('url 1', END, 't:/typed-before-the-restart', 'w:1500')
    finally: stop(app)
    before = panels(); app = start()
    try:
        act('w:2500', 's:panels-restarted', 'send 1', 'w:1500')
        expect('drafts are back after a restart', arrived()[-1]['path'] == '/login/typed-before-the-restart')
    finally: stop(app)
    expect('panels, tabs and environments are back after a restart', panels() == before and len(before['panels']) == 3)
    scan = subprocess.run([sys.executable, HERE / 'secret_scan.py', P, profile.STAGING_SECRET, profile.BILLING_SECRET], capture_output=True, text=True).stdout; print(scan.strip())
    expect('no secret of any panel anywhere', scan.strip().endswith(' 0 hits')); expect('no panic with panels', 'panicked' not in (P / 'app.log').read_text(errors='replace'))


if __name__ == '__main__':
    failed = []
    def expect(name, ok): print('ok   ' if ok else 'FAIL ', name); failed.extend([] if ok else [name])
    folder = pathlib.Path(sys.argv[1])
    if folder.exists() and any(folder.iterdir()) and not (folder / 'llm-script.json').exists(): raise SystemExit(f'{folder} is not an empty folder')
    check(folder, expect); sys.exit(bool(failed))
