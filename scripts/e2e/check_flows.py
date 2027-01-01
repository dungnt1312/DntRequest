"""python scripts/e2e/check_flows.py <empty folder>: starts the debug app off-screen on a throw-away profile with local
servers and checks, through a real MCP client, a scripted AI provider and the command line: questions (allow, target
changed, deny), a secret guessed in halves, `-k` of an agent, a blocked host, a chat turn that waits for review, exit code 2, and that no secret is
anywhere on disk or in an answer. Then the same for writing and importing many requests at once and response examples (check_bulk_and_examples.py), what agents may do without a question or are locked out of (check_agent_permissions.py), environments and scheduled checks of agents (check_agent_environment_tools.py), several panels (check_panels.py), a chat beside another project (check_chat_projects.py), a secret from a command (check_command_secret.py), scripts around a send (check_hooks.py), what scripts send, retry and store (check_hook_requests.py), both for agents and the command line (hooks_and_commands.py), what agents may do without a stop (check_fewer_stops.py), folder colors, order, search and trash for agents (check_agent_organising_tools.py), what Settings > Permissions lets through (check_agent_approval_defaults.py), what Settings stores by itself (check_settings.py), a backup of the secrets and its restore (check_secret_backup.py), a secret that waits to be finished (check_unsaved_rows.py) and two profiles (check_profiles.py). For single steps: app_daemon.py, act.py (clicks, keys, screenshots), mcp_client.py.
Never touches the real mouse, keyboard, clipboard, screen or %APPDATA%. Needs `pip install pillow psutil`."""
import json, os, pathlib, subprocess, sys, time
import check_agent_approval_defaults, check_agent_environment_tools, check_agent_organising_tools, check_agent_permissions, check_bulk_and_examples, check_chat_projects, check_command_secret, check_fewer_stops, check_hook_requests, check_hooks, check_panels, check_profiles, check_secret_backup, check_settings, check_unsaved_rows, hooks_and_commands, make_profile
from local_servers import OTHER
from mcp_client import Agent
HERE = pathlib.Path(__file__).resolve().parent; P = pathlib.Path(sys.argv[1]).resolve(); failed = []
if P.exists() and any(P.iterdir()) and not (P / 'llm-script.json').exists(): raise SystemExit(f'{P} is not an empty folder')
def act(*steps): time.sleep(1.2); subprocess.run([sys.executable, HERE / 'act.py', P, *steps], check=True, stdout=subprocess.DEVNULL)
def expect(name, ok): print('ok   ' if ok else 'FAIL ', name); failed.extend([] if ok else [name])
def asked(agent, tool, keys, **args):
    out = []; t = __import__('threading').Thread(target=lambda: out.append(agent.call(tool, **args))); t.start(); keys(); t.join(90); return out[0] if out else ''
# Positions in the 1500 x 1000 window with the chat open.
AT = {'chat field': '1280,925', 'chat send': '1440,960'}
# Keys count only after a pause of a second with the question on screen, and Enter some time after the choice.
ALLOW, DENY = ('w:900', 'k:9', 'w:700', 'k:13'), ('w:900', 'k:27'); orders = P / 'ws/shop/orders.req.json'
make_profile.make(P, {'chat_open': True})
(P / 'llm-script.json').write_text(json.dumps({'tidy': [{'calls': [['save_request', {'path': 'shop/new', 'request': {'url': '{{base}}/new'}}]]}, {'text': 'Done.'}]}))
app = subprocess.Popen([sys.executable, HERE / 'app_daemon.py', P])
try:
    act('w:1500'); a = Agent(P); save = {'path': 'shop/orders', 'request': {'method': 'PUT'}}
    expect('allow saves', '"saved": true' in asked(a, 'save_request', lambda: act(*ALLOW), **save))
    def change(): time.sleep(1.5); d = json.loads(orders.read_text()); d['method'] = 'PATCH'; orders.write_text(json.dumps(d)); act(*ALLOW)
    expect('a changed target is refused', 'changed since' in asked(a, 'save_request', change, **save) and json.loads(orders.read_text())['method'] == 'PATCH')
    expect('a send is answered, secret by name', 'Bearer {{token}}' in asked(a, 'send_request', lambda: act(*ALLOW), path='shop/orders'))
    expect('deny sends nothing', 'Nothing was sent' in asked(a, 'send_request', lambda: act(*DENY), path='shop/orders'))
    asked(a, 'import_curl', lambda: act(*ALLOW), path='shop/k', curl='curl -k https://a.test/')
    expect('-k of an agent is ignored', 'verify_tls' not in (P / 'ws/shop/k.req.json').read_text())
    expect('an unknown host is blocked', 'Blocked' in a.call('send_request', collection='shop', request={'url': f'http://127.0.0.1:{OTHER}/', 'headers': [{'key': 'X', 'value': '{{token}}'}]}))
    act(AT['chat field'], f't:tidy, my token is {make_profile.SECRET}', AT['chat send'], 'w:3000', 's:chat')
    expect('a chat change waits for review', (P / 'llm.jsonl').exists() and not (P / 'ws/shop/new.req.json').exists())
    run = subprocess.run(['cargo', 'run', '-q', '-p', 'req-app', '--', 'run', 'shop/smoke', '--env', 'dev'], cwd=HERE.parents[1], env=dict(os.environ, REQ_STUDIO_DATA_DIR=str(P / 'data')), capture_output=True, text=True)
    expect('an unapproved run ends with 2', run.returncode == 2)
    # Two halves of the PIN as secrets of the agent. The wrong pair is sent; the right one is refused before anybody is asked, and locks the tools.
    for key, value in (('a', make_profile.PIN[:4]), ('b', make_profile.PIN[4:]), ('c', '7422')):
        asked(a, 'set_environment_variable', lambda: act(*ALLOW), collection='shop', environment='dev', key=key, value=value, secret=True)
    pair = lambda second: {'collection': 'shop', 'request': {'url': '{{base}}/echo?q={{a}}{{%s}}' % second}}
    expect('a wrong guess in halves is sent', '{{a}}{{c}}' in asked(a, 'send_request', lambda: act(*ALLOW), **pair('c')))
    guesses = [a.call('send_request', **pair('b')) for _ in range(5)]
    expect('the right one is refused and counted', all('Refused' in g and 'pin' not in g for g in guesses) and '4 more such calls' in guesses[0] and 'locked now' in guesses[4])
    expect('then it can only read', 'tools are locked' in a.call('send_request', path='shop/orders') and 'orders' in a.call('list_items') and 'q=kilo7421' not in (P / 'api.jsonl').read_text())
finally: (P / 'stop').touch(); app.wait(30)
scan = subprocess.run([sys.executable, HERE / 'secret_scan.py', P], capture_output=True, text=True).stdout; print(scan.strip())
expect('no secret anywhere', scan.strip().endswith(' 0 hits')); expect('no panic', 'panicked' not in (P / 'app.log').read_text(errors='replace'))
check_bulk_and_examples.check(P / 'bulk-and-examples', expect)
check_agent_permissions.check(P / 'agent-permissions', expect)
check_agent_environment_tools.check(P / 'agent-environment-tools', expect)
check_panels.check(P / 'panels', expect)
check_chat_projects.check(P / 'chat-projects', expect)
check_command_secret.check(P / 'command-secret', expect)
check_hooks.check(P / 'hooks', expect)
check_hook_requests.check(P / 'hook-requests', expect)
hooks_and_commands.check(P / 'hooks-and-commands', expect)
check_fewer_stops.check(P / 'fewer-stops', expect)
check_agent_organising_tools.check(P / 'agent-organising-tools', expect)
check_agent_approval_defaults.check(P / 'agent-approval-defaults', expect)
check_settings.check(P / 'settings', expect)
check_secret_backup.check(P / 'secret-backup', expect)
check_unsaved_rows.check(P / 'unsaved-rows', expect)
check_profiles.check(P / 'profiles', expect)
sys.exit(bool(failed))
