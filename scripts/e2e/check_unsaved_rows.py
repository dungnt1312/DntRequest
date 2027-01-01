"""python check_unsaved_rows.py <empty folder>: a secret that is too short to be saved is still in its row, hidden, after another environment was shown; finished, it is
stored for its own environment only, although the other one has a variable of the same name. Closing the tab asks while one waits. Called by check_flows.py."""
import pathlib, subprocess, sys, time
import make_profile
from make_profile import CID, SECRET
from profile_store import put, read_vaults, vault
from local_servers import API
HERE = pathlib.Path(__file__).resolve().parent
SHORT, REST, OF_STAGING = 'k3y', '-finished-E2E-9182', 'st4ging-E2E-Value-5520'
# Positions in the 1500 x 1000 window without the chat.
AT = {'collection': 'r:60,158', 'its settings': '96,176', 'all': '350,169', 'dev': '350,210', 'staging': '350,238', 'token in dev': '1150,273',
      'select all': 'c:ctrl+65', 'end': 'k:35', 'close tab': 'c:ctrl+87', 'esc': 'k:27'}


def check(folder, expect):
    P = pathlib.Path(folder).resolve(); make_profile.make(P); data = P / 'data'
    put(P / 'ws/shop/environments/staging.env.json', {'name': 'staging', 'variables': [{'key': 'token', 'secret': True}]})
    vault(data, CID, P / 'ws', 'shop', allowed_hosts=[f'127.0.0.1:{API}'], environments={'dev': {'secrets': {'token': SECRET}}, 'staging': {'secrets': {'token': OF_STAGING}}})
    def act(*steps): time.sleep(.5); subprocess.run([sys.executable, HERE / 'act.py', P, *(AT.get(step, step) for step in steps), 'w:900'], check=True, stdout=subprocess.DEVNULL)
    def tokens(): environments = read_vaults(data)[CID]['environments']; return tuple(environments[name]['secrets']['token'] for name in ('dev', 'staging'))
    app = subprocess.Popen([sys.executable, HERE / 'app_daemon.py', P])
    try:
        act('w:2500', 'collection', 'w:700', 'its settings', 'w:1500', 'dev', 'w:500', 'token in dev', 'select all', f't:{SHORT}', 'w:900', 's:short-in-dev')
        expect('a short secret is not stored', tokens() == (SECRET, OF_STAGING))
        act('staging', 'w:500', 's:staging', 'all', 'w:500', 's:all'); expect('nor is it when another environment is shown', tokens() == (SECRET, OF_STAGING))
        act('dev', 'w:500', 's:back-in-dev', 'token in dev', 'end', f't:{REST}', 'w:900', 's:finished')
        expect('finished, it is stored, and in dev only', tokens() == (SHORT + REST, OF_STAGING))
        act('token in dev', 'select all', f't:{SHORT}', 'w:900', 'staging', 'w:500', 'close tab', 'w:700', 's:closing'); act('esc', 'w:500', 's:still-open', 'dev', 'w:500', 's:back-again')
        expect('one that is left behind changes nothing', tokens() == (SHORT + REST, OF_STAGING))
        # Else the app asks before it ends.
        act('token in dev', 'end', f't:{REST}'); expect('and can be finished later', tokens() == (SHORT + REST, OF_STAGING))
    finally: (P / 'stop').touch(); app.wait(40)
    scan = subprocess.run([sys.executable, HERE / 'secret_scan.py', P, SHORT + REST, OF_STAGING], capture_output=True, text=True).stdout; print(scan.strip())
    expect('unsaved rows: no secret anywhere', scan.strip().endswith(' 0 hits')); expect('unsaved rows: no panic', 'panicked' not in (P / 'app.log').read_text(errors='replace'))


if __name__ == '__main__':
    failed = []
    def expect(name, ok): print('ok   ' if ok else 'FAIL ', name, flush=True); failed.extend([] if ok else [name])
    check(sys.argv[1], expect); sys.exit(bool(failed))
