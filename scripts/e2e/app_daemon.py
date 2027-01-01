"""python app_daemon.py <profile folder> [NAME=value ...]: servers + the debug app off-screen (through cargo run), until `stop` appears.
A watchdog ends the app at once when any window of it touches a monitor."""
import os, subprocess, sys, time, pathlib, psutil, json
import window_driver as wd, local_servers
P = pathlib.Path(sys.argv[1]).resolve(); REPO = pathlib.Path(__file__).resolve().parents[2]
(P / 'stop').unlink(missing_ok=True); (P / 'pid').unlink(missing_ok=True)
local_servers.start(str(P))
env = {**os.environ, 'REQ_STUDIO_DATA_DIR': str(P / 'data'), 'REQ_STUDIO_CAPTURE': '1', 'REQ_STUDIO_CAPTURE_SIZE': '1500x1000', 'RUST_BACKTRACE': '1', **dict(a.split('=', 1) for a in sys.argv[2:])}
with open(P / 'app.log', 'a') as log:
    cargo = subprocess.Popen(['cargo', 'run', '-q', '-p', 'req-app'], cwd=REPO, env=env, stdout=log, stderr=log, creationflags=0x08000000)
def find_app():
    # While cargo compiles, its children come and go between being listed and being asked for their name.
    try: return next((c for c in psutil.Process(cargo.pid).children(True) if c.name().lower() == 'reqstudio.exe'), None)
    except psutil.NoSuchProcess: return None
def end_cargo():
    # With its children: left alone it would go on compiling and then start the app without this watchdog.
    try: own = [psutil.Process(cargo.pid), *psutil.Process(cargo.pid).children(True)]
    except psutil.NoSuchProcess: return
    for process in own:
        try: process.kill()
        except psutil.NoSuchProcess: pass
app = None
while cargo.poll() is None and not (P / 'stop').exists():
    app = app or find_app()
    if app:
        if wd.on_screen(app.pid): app.kill(); print('ABORTED: window on a monitor'); break
        if not (P / 'pid').exists() and wd.windows(app.pid): (P / 'pid').write_text(str(app.pid))
    time.sleep(.05)
code = cargo.poll()
if app and app.is_running(): 
    for h, _ in wd.windows(app.pid): wd.U.PostMessageW(h, 0x10, 0, 0)
    try: app.wait(8)
    except psutil.TimeoutExpired: print('did not close by itself'); app.kill()
if code is None: 
    try: cargo.wait(5)
    except subprocess.TimeoutExpired: end_cargo()
(P / 'pid').unlink(missing_ok=True); print('ended', code)
