"""python check_secret_backup.py <empty folder>: Settings > Storage > "Secrets backup". A short password and two different ones are refused, then
one file is written. The vaults are removed, as on a new computer, and the app starts again: a wrong password says so and changes nothing, the right
one shows the collection, a further Enter does nothing, and the button brings the secret and the allowed host back. No secret is on disk in plain text, and no tool knows of a backup.
The file dialogs of Windows are not part of it: while the app is captured, files go to and come from REQ_STUDIO_DEV_SAVE_DIR. Called by check_flows.py."""
import pathlib, subprocess, sys, time
import make_profile
from mcp_client import Agent
from profile_store import read_vaults
HERE = pathlib.Path(__file__).resolve().parent
PASSWORD = 'correct horse battery'
# Positions in the 1500 x 1000 window with the chat closed.
AT = {'open': 'c:ctrl+188', 'Storage': '418,322', 'back up': '1310,450', 'restore': '1310,496', 'all': 'c:ctrl+65', 'enter': 'k:13', 'esc': 'k:27', 'tab': 'k:9',
      # A dialog moves up a little when a message stands in it: these points are inside the field with and without one.
      'password': '750,530', 'repeat': '750,594', 'choose': '530,508', 'restore password': '750,567', 'go': '950,612'}


def check(folder, expect):
    P = pathlib.Path(folder).resolve(); make_profile.make(P, policy={'mcp': 'ask'}, strict=False); data, saved = P / 'data', P / 'saved'; saved.mkdir(); file = saved / 'ws.dntsecrets'
    def act(*steps): time.sleep(.5); subprocess.run([sys.executable, HERE / 'act.py', P, *(AT.get(step, step) for step in steps), 'w:700'], check=True, stdout=subprocess.DEVNULL)
    def secret(): return read_vaults(data).get(make_profile.CID, {}).get('environments', {}).get('dev', {}).get('secrets', {}).get('token')
    def start(): return subprocess.Popen([sys.executable, HERE / 'app_daemon.py', P, f'REQ_STUDIO_DEV_SAVE_DIR={saved}'])
    def end(app): (P / 'stop').touch(); app.wait(40)
    app = start()
    try:
        act('w:2500', 'active:1', 'open', 'w:900', 'Storage', 'w:500', 's:backup-settings', 'back up', 'w:500', 's:backup-dialog')
        act('t:too short', 'enter', 's:backup-short'); expect('a short password writes nothing', not file.exists())
        act('password', 'all', f't:{PASSWORD}', 'repeat', 't:correct horse batterY', 'enter', 's:backup-different'); expect('nor do two different ones', not file.exists())
        act('repeat', 'all', f't:{PASSWORD}', 'enter', 'w:2500', 's:backup-done'); expect('the same twice writes one file', [f.name for f in saved.iterdir()] == [file.name])
        expect('no tool knows of it', 'backup' not in str(Agent(P).post('tools/list', {})).lower())
    finally: end(app)
    for vault in (data / 'vault').glob('*.vault'): vault.unlink()
    app = start()
    try:
        act('w:2500', 'active:1', 'open', 'w:900', 'Storage', 'w:500', 'restore', 'w:500', 's:restore-dialog')
        act('choose', 'restore password', 't:wrong password', 'enter', 'w:2000', 's:restore-wrong'); expect('a wrong password restores nothing', not secret())
        act('restore password', 'all', f't:{PASSWORD}', 'enter', 'w:2000', 's:restore-preview'); expect('looking restores nothing', not secret())
        act('enter', 'w:1500'); expect('nor does Enter before anything has the focus', not secret())
        act('tab', 'tab', 's:restore-focus', 'go', 'w:1500', 's:restore-done'); expect('the button restores the secret', secret() == make_profile.SECRET)
        vault = read_vaults(data)[make_profile.CID]; expect('and hosts and policy', len(vault['allowed_hosts']) == 1 and vault['environments']['dev']['policy'] == {'mcp': 'ask'})
        act('restore', 'w:500', 'choose', 'restore password', f't:{PASSWORD}', 'enter', 'w:2000', 's:restore-nothing-left', 'esc', 's:restore-closed')
    finally: end(app)
    scan = subprocess.run([sys.executable, HERE / 'secret_scan.py', P, PASSWORD], capture_output=True, text=True).stdout; print(scan.strip())
    expect('backup: no secret and no password anywhere', scan.strip().endswith(' 0 hits')); expect('backup: no panic', 'panicked' not in (P / 'app.log').read_text(errors='replace'))


if __name__ == '__main__':
    failed = []
    def expect(name, ok): print('ok   ' if ok else 'FAIL ', name, flush=True); failed.extend([] if ok else [name])
    check(sys.argv[1], expect); sys.exit(bool(failed))
