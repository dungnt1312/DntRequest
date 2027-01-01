"""python check_profiles.py <empty folder>: two profiles, each in a window of its own, off-screen. Nothing changes for who uses one;
a new profile gets its folder, window, title, port and token; a second start of an open one brings that window to the front and ends;
an unknown name creates nothing; the update waits for the other window; a deleted profile is gone; and nothing one profile was given is
in the folder of the other. Called by check_flows.py."""
import json, pathlib, shutil, sys, threading, time, urllib.error
import local_servers, make_profile
from local_servers import API
from mcp_client import Agent, PORT, TOKEN
from profile_apps import Apps, asked_to_front, title
from profile_store import make_strict, put, read_vaults, vault
WORK_SECRET, WORK_TOKEN = 'w0rk-E2E-Value-5528', 'e2e-token-of-the-work-profile'
ENTER, ESC, TAB = 13, 27, 9
# Positions in the 1500 x 1000 window.
AT = {'chip': (84, 19), 'more work': (1352, 318), 'update': (1394, 67)}
# In the menu of a profile that has no window here.
MENU = {'folder': (1230, 348), 'edit': (1230, 374), 'shortcut': (1230, 400), 'delete': (1230, 435)}


def files_with(folder, value):
    """Files below `folder` that hold the value, in the clear or in a vault."""
    found = [f for f in folder.rglob('*') if f.is_file() and any(form in f.read_bytes() for form in (value.encode(), value.encode('utf-16le')))]
    vaults = [v.parent.parent for v in folder.rglob('*.vault')]
    return found + [data for data in set(vaults) if value in json.dumps(read_vaults(data))]


def give(P, root, name, secret, port, token):
    """Fills the data root of a profile: a project of its own, a request that names the profile in its address, a secret and the MCP server."""
    made = P / f'made-{name}'; make_profile.make(made); ws, prefs = made / 'ws', json.loads((made / 'data/ui-prefs.json').read_text())
    put(ws / 'shop/orders.req.json', {'method': 'GET', 'url': '{{base}}/orders-of-' + name, 'auth': {'type': 'bearer', 'token': '{{token}}'}})
    root.mkdir(parents=True, exist_ok=True)
    vault(root, make_profile.CID, ws, 'shop', allowed_hosts=[f'127.0.0.1:{API}'], environments={'dev': {'secrets': {'token': secret, 'session': ''}}})
    make_strict(root); prefs.update(mcp_server_port=port, mcp_server_token=token); put(root / 'ui-prefs.json', {k: v for k, v in prefs.items() if v is not None}); shutil.rmtree(made / 'data')


def check(folder, expect):
    P = pathlib.Path(folder).resolve(); apps = Apps(P); put(P / 'llm-script.json', {})
    local_servers.start(str(P))
    default, profiles = apps.roaming / 'ReqStudio', apps.roaming / 'ReqStudio-profiles'
    def listed(): f = default / 'profiles.json'; return json.loads(f.read_text(encoding='utf8'))['profiles'] if f.exists() else []
    def palette(win, command): win.key(0x50, ('ctrl', 'shift')); win.text(command); win.key(ENTER); time.sleep(.8)
    def until(what, seconds=15):
        end = time.time() + seconds
        while time.time() < end and not what(): time.sleep(.1)
        return what()
    def work_menu(name): a.click(*AT['more work']); apps.shot(a, f'menu-before-{name}'); a.click(*MENU[name])
    def arrived(path): f = P / 'api.jsonl'; return [l for l in map(json.loads, f.read_text(encoding='utf8').splitlines()) if l.get('path') == path] if f.exists() else []
    def send(win, path): win.key(ENTER, ('ctrl',)); return until(lambda: arrived(path), 8)

    give(P, default, 'default', make_profile.SECRET, PORT, TOKEN)
    try:
        # One profile: as before.
        a = apps.start(); apps.shot(a, 'alone')
        expect('alone, the title names no profile', title(a) == 'orders · DntRequest')
        expect('alone, no file of profiles is made', not profiles.exists() and not (default / 'profiles.json').exists())
        expect('Default sends', send(a, '/orders-of-default'))

        # A second one, made in the window of the first.
        palette(a, 'New profile'); a.text('Work'); apps.shot(a, 'new-profile-dialog')
        w = apps.opened(lambda: a.key(ENTER)); work = listed()[0]; root = profiles / work['id']
        expect('the new profile is a window of its own', until(lambda: title(w).endswith('Work · DntRequest')) and w.pid != a.pid)
        expect('and the first one names its profile now', until(lambda: title(a) == 'orders · Default · DntRequest'))
        expect('its collections are not in those of Default', until(lambda: (apps.user / 'Documents/ReqStudio-profiles' / work['folder']).is_dir()) and not (apps.user / 'Documents/ReqStudio').exists())
        apps.shot(a, 'window-default'); apps.shot(w, 'window-work')
        apps.close(w); shutil.rmtree(root); give(P, root, 'work', WORK_SECRET, None, WORK_TOKEN)

        w = apps.start('--profile', 'work'); expect('it opens by name', title(w) == 'orders · Work · DntRequest')
        expect('Work sends', send(w, '/orders-of-work'))
        seen = lambda path: {l['headers'].get('authorization', l['headers'].get('Authorization')) for l in arrived(path)}
        expect('each with its own secret', (seen('/orders-of-default'), seen('/orders-of-work')) == ({f'Bearer {make_profile.SECRET}'}, {f'Bearer {WORK_SECRET}'}))

        # The MCP server: the port the profile was given, its own token, its own projects.
        port = work['mcp_port']; agent, other = Agent(P), Agent(P, port=port, token=WORK_TOKEN)
        expect('each server answers for its own project', 'orders-of-default' in agent.call('read_request', path='shop/orders') and 'orders-of-work' in other.call('read_request', path='shop/orders'))
        def refused(port, token):
            try: Agent(P, port=port, token=token)
            except urllib.error.HTTPError as error: return error.code == 401
        expect('a token opens nothing of the other profile', refused(port, TOKEN) and refused(PORT, WORK_TOKEN))
        expect('agents hear nothing of profiles', 'profile' not in json.dumps(agent.post('tools/list', {})).lower())

        # Starting what is open: its window comes to the front, nothing else happens.
        asked_to_front(a); asked_to_front(w); before = len(apps.running())
        ended = apps.ends('--profile', work['id'])[0]
        expect('a second start of an open profile ends', ended == 0 and len(apps.running()) == before)
        expect('and brings that window to the front, no other', asked_to_front(w) and not asked_to_front(a))

        # A name nobody has.
        state = sorted(str(f) for f in apps.roaming.rglob('*ReqStudio*')), listed()
        asks = apps.start('--profile', 'Nope'); apps.shot(asks, 'unknown-profile'); expect('an unknown profile asks which one', title(asks) == 'Choose a profile'); apps.close(asks)
        code, text = apps.ends('run', 'shop/smoke', '--profile', 'Nope')
        expect('a run with an unknown profile ends with 2 and names no other', code == 2 and 'Nope' in text and 'Work' not in text)
        expect('and nothing was created', state == (sorted(str(f) for f in apps.roaming.rglob('*ReqStudio*')), listed()))
        expect('a run without an approval in that profile ends with 2', apps.ends('run', 'shop/smoke', '--env', 'dev', '--profile', 'work', '--workspace', str(P / 'made-work/ws'))[0] == 2)

        # Chip, menu, settings.
        a.click(*AT['chip']); apps.shot(a, 'chip-menu'); a.key(ESC)
        palette(a, 'Profiles'); time.sleep(1); apps.shot(a, 'settings-profiles')
        work_menu('shortcut'); time.sleep(1); apps.shot(a, 'shortcut-created')
        expect('the shortcut is where captures save', [f.name for f in (P / 'saved').iterdir()] == ['DntRequest - work.lnk'])
        work_menu('delete'); a.text('Work'); a.key(ENTER); a.key(ESC); time.sleep(1); expect('an open profile is not deleted', len(listed()) == 1 and root.is_dir())
        work_menu('edit'); a.key(0x41, ('ctrl',)); a.text('Office'); apps.shot(a, 'edit-profile-dialog'); a.key(ENTER)
        expect('a new name reaches the other window', until(lambda: title(w) == 'orders · Office · DntRequest'))

        # What was given to one is not in the other.
        expect('no value of Work is in the folder of Default', not files_with(default, WORK_SECRET) and not files_with(default, 'orders-of-work') and not files_with(default, WORK_TOKEN))
        expect('no value of Default is in the folder of Work', not files_with(root, make_profile.SECRET) and not files_with(root, 'orders-of-default') and not files_with(root, TOKEN))
        expect('each is in its own', all(files_with(*pair) for pair in ((default, make_profile.SECRET), (default, 'orders-of-default'), (root, WORK_SECRET), (root, 'orders-of-work'))))

        # Deleting it, with its window closed and its name typed.
        expect('its window closes', apps.close(w)); time.sleep(3)
        work_menu('delete'); a.text('Work'); a.key(ENTER); time.sleep(.5); apps.shot(a, 'delete-dialog-wrong-name')
        expect('the old name does not confirm', len(listed()) == 1 and root.is_dir())
        a.key(0x41, ('ctrl',)); a.text('Office'); apps.shot(a, 'delete-dialog'); a.key(ENTER)
        expect('the profile and its folder are gone', until(lambda: not listed()) and until(lambda: not any(profiles.iterdir())))
        expect('its collections stay', (P / 'made-work/ws/shop/orders.req.json').is_file())
        expect('and Default is alone again', until(lambda: title(a) == 'orders · DntRequest') and not (default / 'profiles.json').exists()); apps.shot(a, 'after-delete')
        apps.close(a)

        # The update waits for the other window.
        a = apps.start(REQ_STUDIO_OFFER_UPDATE='1'); palette(a, 'New profile'); a.text('Second'); w = apps.opened(lambda: a.key(ENTER))
        told = lambda: (P / 'app.log').read_text(errors='replace').count('Close the other DntRequest windows to update: Second.')
        a.click(*AT['update']); apps.shot(a, 'update-other-window-open'); expect('no update while another window is open, and it is named', until(lambda: told() == 1, 5))
        apps.close(w); time.sleep(3); a.click(*AT['update']); apps.shot(a, 'update-only-window'); expect('alone it is not refused for that', told() == 1)
    finally: apps.end()
    expect('no window came near a screen', not apps.aborted)
    log = (P / 'app.log').read_text(errors='replace'); expect('no panic with profiles', 'panicked' not in log)


if __name__ == '__main__':
    failed = []
    def expect(name, ok): print('ok   ' if ok else 'FAIL ', name, flush=True); failed.extend([] if ok else [name])
    folder = pathlib.Path(sys.argv[1])
    if folder.exists() and any(folder.iterdir()): raise SystemExit(f'{folder} is not an empty folder')
    check(folder, expect); sys.exit(bool(failed))
