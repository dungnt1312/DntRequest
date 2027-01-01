"""python check_chat_projects.py <empty folder>: a chat that belongs to project ws gets text typed while project billing had the
focus. The AI provider never sees the secret of billing, also when its panel was closed before the send. Called by
check_flows.py."""
import json, pathlib, subprocess, sys, time
import make_two_panel_profile as profile
HERE = pathlib.Path(__file__).resolve().parent
# Positions in the 1500 x 1000 window with three panels and the chat.
AT = {'panel ws': '473,680', 'panel billing': '886,860', 'chat field': '1280,925', 'chat send': '1440,960'}


def check(folder, expect):
    P = pathlib.Path(folder).resolve()
    profile.make(P, 'three', chat_open=True)
    (P / 'llm-script.json').write_text(json.dumps({'question': [{'text': 'Ok.'}]}))
    def act(*steps): time.sleep(.6); subprocess.run([sys.executable, HERE / 'act.py', P, *(AT.get(step, step) for step in steps)], check=True, stdout=subprocess.DEVNULL)
    def last_question():
        body = json.loads((P / 'llm.jsonl').read_text(encoding='utf8').splitlines()[-1])['body']
        return [m['content'] for m in body['messages'] if m['role'] == 'user'][-1]
    app = subprocess.Popen([sys.executable, HERE / 'app_daemon.py', P])
    try:
        act('w:2500', 'panel ws', 'chat field', 't:question one', 'chat send', 'w:1500')
        act('panel billing', 'w:400', 'chat field', f't:question two {profile.BILLING_SECRET}', 'w:400', 's:chat-elsewhere', 'panel ws', 'w:400', 'chat send', 'w:1500', 's:chat-back')
        expect('text typed beside another project is sent without its secret', last_question() == 'question two {{key}}')
        act('panel billing', 'w:400', 'chat field', f't:question three {profile.BILLING_SECRET}', 'w:400', 'panel billing', 'c:ctrl+shift+80', 'w:500', 't:close panel', 'w:500', 'k:13', 'w:900', 's:chat-closed')
        panels = json.loads((P / 'data/ui-prefs.json').read_text(encoding='utf8'))['panels']['panels']
        act('panel ws', 'w:400', 'chat send', 'w:1500')
        expect('also when that project was closed before the send', len(panels) == 2 and last_question() == 'question three {{key}}')
    finally: (P / 'stop').touch(); app.wait(40)
    expect('the provider never got the secret', profile.BILLING_SECRET not in (P / 'llm.jsonl').read_text(encoding='utf8'))
    scan = subprocess.run([sys.executable, HERE / 'secret_scan.py', P, profile.STAGING_SECRET, profile.BILLING_SECRET], capture_output=True, text=True).stdout; print(scan.strip())
    expect('no secret of any chat anywhere', scan.strip().endswith(' 0 hits'))


if __name__ == '__main__':
    failed = []
    def expect(name, ok): print('ok   ' if ok else 'FAIL ', name); failed.extend([] if ok else [name])
    folder = pathlib.Path(sys.argv[1])
    if folder.exists() and any(folder.iterdir()) and not (folder / 'llm-script.json').exists(): raise SystemExit(f'{folder} is not an empty folder')
    check(folder, expect); sys.exit(bool(failed))