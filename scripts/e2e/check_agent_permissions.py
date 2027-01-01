"""python check_agent_permissions.py <empty folder>: the debug app off-screen with the permissions it has at first; a real MCP client
sends without a question, reads a long answer in pages, sets several variables with one question, gets a yes for the session and one
for a question nobody answered, and is locked out of writing, not of reading, after five guesses. Called by check_flows.py.
Takes a good minute: one question has to run out of time."""
import json, pathlib, subprocess, sys, threading, time
import make_profile
from mcp_client import Agent
HERE = pathlib.Path(__file__).resolve().parent
# Keys count only after a pause of a second with the question on screen, and Enter some time after the choice.
ALLOW, DENY, SESSION = ('w:900', 'k:9', 'w:700', 'k:13'), ('w:900', 'k:27'), ('w:900', 'c:shift+9', 'w:700', 'k:13')
# In the 1500 x 1000 window; see agents-inbox.png, agents-inbox-question.png and agents-settings.png.
AT = {'show question': '1408,155', 'allow next time': '1393,305', 'settings mcp': '418,446',
      # At the top of Settings > MCP server: locked tools, below them what is allowed for the session.
      'unlock': '1300,297', 'revoke': '1340,392'}


def check(folder, expect):
    P = pathlib.Path(folder).resolve(); make_profile.make(P, policy={}); shop = P / 'ws/shop'
    def act(*steps): time.sleep(1.2); subprocess.run([sys.executable, HERE / 'act.py', P, *(AT.get(step, step) for step in steps)], check=True, stdout=subprocess.DEVNULL)
    def asked(tool, keys, **args):
        out = []; t = threading.Thread(target=lambda: out.append(agent.call(tool, **args))); t.start(); act(*keys); t.join(90); return out[0] if out else ''
    def quick(tool, **args):
        start = time.time(); answer = agent.call(tool, **args); return answer if time.time() - start < 20 else 'took so long that somebody was asked'
    def variables(): return {row['key']: row for row in json.loads((shop / 'environments/dev.env.json').read_text(encoding='utf8'))['variables']}
    app = subprocess.Popen([sys.executable, HERE / 'app_daemon.py', P])
    try:
        act('w:1500'); agent = Agent(P)
        # 1 and 7: a send outside production asks nobody; its time limit has a limit.
        expect('an agent sends without a question', 'Bearer {{token}}' in quick('send_request', path='shop/orders'))
        expect('a time limit above the highest is said to be lowered', 'capped at 300' in quick('send_request', path='shop/orders', timeout_seconds=900))
        # 5: the server sends the body back inside JSON.
        text = ''.join(f'line {n} of a long text. ' for n in range(2000))
        sent = json.loads(quick('send_request', collection='shop', environment='dev', request={'method': 'POST', 'url': '{{base}}/echo', 'body': {'type': 'raw', 'content_type': 'text/plain', 'text': text}, 'auth': {'type': 'bearer', 'token': '{{token}}'}}))
        body, at, pages = sent['body'], sent.get('next_offset'), 1
        while at is not None and pages < 20:
            page = json.loads(quick('read_response_body', response_id=sent['response_id'], offset=at)); body, at, pages = body + page['body'], page.get('next_offset'), pages + 1
        expect('a long answer is read to its end', pages > 1 and json.loads(body)['body'] == text and '{{token}}' in body)
        expect('or only a part of it', json.loads(quick('read_response_body', response_id=sent['response_id'], json_path='$.method'))['body'] == '"POST"')
        # 6: one question for all of them, and all or none.
        several = {'collection': 'shop', 'environment': 'dev', 'variables': [{'key': 'region', 'value': 'eu', 'secret': False}, {'key': 'fresh', 'value': 'fresh-e2e-value-1'}, {'key': 'later', 'value': 'x', 'secret': False, 'enabled': False}]}
        expect('a no to several variables writes none', 'refused by the user' in asked('set_variables', ('w:500', 's:agents-variables', *DENY), **several) and 'region' not in variables())
        expect('a yes writes all of them', '"saved": true' in asked('set_variables', ALLOW, **several) and variables()['region']['value'] == 'eu' and {'fresh', 'later'} <= set(variables()))
        # 3: nobody answers, the user allows it later, and it passes once.
        told = agent.call('create_folder', path='shop/unattended')
        expect('a question nobody answered is no refusal by the user', 'nobody answered in time' in told and 'refused by the user' not in told and not (shop / 'unattended').exists())
        act('c:ctrl+shift+77', 'w:1500', 's:agents-inbox', 'show question', 'w:900', 's:agents-inbox-question', 'allow next time', 'w:1500', 's:agents-inbox-allowed', 'k:27', 'w:600')
        quick('create_folder', path='shop/unattended')
        expect('the same call passes after "Allow next time"', (shop / 'unattended').is_dir())
        expect('another one is asked about', 'refused by the user' in asked('create_folder', DENY, path='shop/other') and not (shop / 'other').exists())
        # 2: the yes for the session is one for Write, not for Delete, nor for another value of a secret.
        asked('create_folder', ('w:500', 's:agents-session-button', *SESSION), path='shop/one')
        quick('create_folder', path='shop/two')
        expect('"Allow for this session" covers the next call', (shop / 'one').is_dir() and (shop / 'two').is_dir())
        quick('delete_item', path='shop/metrics'); expect('but no group that is denied', (shop / 'metrics.req.json').exists())
        expect('nor another value of a secret', 'refused by the user' in asked('set_environment_variable', DENY, collection='shop', environment='dev', key='token', value='other-e2e-value-2'))
        # 4: a short secret stored again counts and says so; then four more guesses.
        told = quick('set_environment_variable', collection='shop', environment='dev', key='copy', value=make_profile.PIN, secret=True)
        expect('storing a known short value says that it counted', 'counted like a refused call' in told and make_profile.PIN not in told)
        guesses = [quick('create_folder', path=f'shop/{make_profile.PIN}') for _ in range(4)]
        expect('a refusal names the argument and no variable', all('It is in the argument /path.' in guess and '"pin"' not in guess and make_profile.PIN not in guess for guess in guesses))
        expect('after five nothing can be written or sent', all('tools are locked' in quick(tool, path='shop/orders') for tool in ('create_folder', 'send_request')))
        still = quick('list_items'); expect('but still read', 'orders' in still and 'locked' not in still)
        # Both end with a click of the user: with only one of them the next call would pass, or be refused as locked.
        act('s:agents-locked', 'c:ctrl+188', 'w:1200', 'settings mcp', 'w:900', 's:agents-settings', 'revoke', 'w:600', 's:agents-revoked', 'unlock', 'w:600', 'k:27', 'w:600')
        expect('after "Revoke" and "Unlock agent tools" writing is asked about again', 'refused by the user' in asked('create_folder', DENY, path='shop/three') and not (shop / 'three').exists())
    finally: (P / 'stop').touch(); app.wait(40)
    scan = subprocess.run([sys.executable, HERE / 'secret_scan.py', P, 'fresh-e2e-value-1', 'other-e2e-value-2'], capture_output=True, text=True).stdout; print(scan.strip())
    expect('permissions of agents: no secret anywhere', scan.strip().endswith(' 0 hits'))
    expect('permissions of agents: no panic', 'panicked' not in (P / 'app.log').read_text(errors='replace'))


if __name__ == '__main__':
    failed = []
    def expect(name, ok): print('ok   ' if ok else 'FAIL ', name); failed.extend([] if ok else [name])
    check(sys.argv[1], expect); sys.exit(bool(failed))
