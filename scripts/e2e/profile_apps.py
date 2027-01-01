"""Several windows of the debug app off-screen, on a throw-away %APPDATA% and user folder below <folder>. The user's own data, window
and Desktop cannot be met: the app finds its profiles, locks and windows by that %APPDATA%. A watchdog ends everything when a window
touches a monitor."""
import ctypes as C, ctypes.wintypes as W, os, pathlib, subprocess, threading, time, psutil
import window_driver as wd
REPO = pathlib.Path(__file__).resolve().parents[2]; NO_WINDOW = 0x08000000
wd.U.GetPropW.argtypes = [W.HWND, W.LPCWSTR]; wd.U.GetPropW.restype = W.HANDLE
wd.U.RemovePropW.argtypes = [W.HWND, W.LPCWSTR]; wd.U.RemovePropW.restype = W.HANDLE

class Apps:
    def __init__(self, folder):
        self.P = pathlib.Path(folder).resolve(); self.roaming, self.user, self.shots = self.P / 'roaming', self.P / 'user', self.P / 'shots'
        for d in (self.roaming, self.user, self.shots, self.P / 'saved'): d.mkdir(parents=True, exist_ok=True)
        real = pathlib.Path.home()
        # Cargo keeps its real homes; everything the app looks up goes to the folder.
        self.env = {**os.environ, 'CARGO_HOME': os.environ.get('CARGO_HOME', str(real / '.cargo')), 'RUSTUP_HOME': os.environ.get('RUSTUP_HOME', str(real / '.rustup')),
                    'APPDATA': str(self.roaming), 'USERPROFILE': str(self.user), 'REQ_STUDIO_CAPTURE': '1', 'REQ_STUDIO_CAPTURE_SIZE': '1500x1000', 'REQ_STUDIO_DEV_SAVE_DIR': str(self.P / 'saved'), 'RUST_BACKTRACE': '1'}
        self.env.pop('REQ_STUDIO_DATA_DIR', None)
        self.known, self.apps, self.aborted, self.ending, self.began = set(), {}, False, False, time.time()
        self.log = open(self.P / 'app.log', 'a'); self.watch = threading.Thread(target=self._watch, daemon=True); self.watch.start()

    def _watch(self):
        while not self.ending:
            # By who started whom, never by the name alone: the user may have the app open.
            for pid, parent in psutil._ppid_map().items():
                if parent not in self.known or pid in self.known: continue
                try:
                    p = psutil.Process(pid)
                    if p.create_time() < self.began - 1: continue
                    self.known.add(pid)
                    if p.name().lower() == 'reqstudio.exe': self.apps[pid] = p
                except psutil.NoSuchProcess: pass
            for pid, p in list(self.apps.items()):
                if p.is_running() and wd.on_screen(pid): self.aborted = True; p.kill(); print('ABORTED: window on a monitor')
            time.sleep(.03)

    def command(self, *args, **env):
        return subprocess.Popen(['cargo', 'run', '-q', '-p', 'req-app', '--', *args], cwd=REPO, env={**self.env, **env}, stdout=self.log, stderr=self.log, creationflags=NO_WINDOW)

    def running(self): return [pid for pid, p in list(self.apps.items()) if p.is_running() and wd.windows(pid)]

    def start(self, *args, **env):
        """Starts one and returns its window."""
        return self.opened(lambda: self.known.add(self.command(*args, **env).pid))

    def opened(self, by):
        """The window of the process that `by` starts."""
        before = set(self.apps); by(); until = time.time() + 240
        while time.time() < until and not self.aborted:
            new = [pid for pid in self.running() if pid not in before]
            if new: time.sleep(1.5); return wd.Win(new[0])
            time.sleep(.1)
        raise SystemExit('no window appeared')

    def ends(self, *args, **env):
        """Starts one that has to end by itself: (exit code, output)."""
        child = subprocess.Popen(['cargo', 'run', '-q', '-p', 'req-app', '--', *args], cwd=REPO, env={**self.env, **env}, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, creationflags=NO_WINDOW)
        self.known.add(child.pid)
        try: return child.wait(60), child.stdout.read()
        except subprocess.TimeoutExpired: return None, ''

    def close(self, win):
        win.post(0x10, 0, 0)
        try: self.apps[win.pid].wait(15); return True
        except psutil.TimeoutExpired: return False
        except psutil.NoSuchProcess: return True

    def shot(self, win, name): time.sleep(.4); win.image().save(self.shots / f'{name}.png')

    def end(self):
        for pid in self.running(): self.close(wd.Win(pid))
        self.ending = True; self.watch.join(5)
        for p in list(self.apps.values()):
            if p.is_running(): p.kill()
        self.log.close()

def title(win): b = C.create_unicode_buffer(600); wd.U.GetWindowTextW(win.h, b, 600); return b.value

def asked_to_front(win):
    """Whether another start asked for this window since the last time; off-screen the app only notes it."""
    return bool(wd.U.RemovePropW(win.h, 'DntRequest.AskedToFront'))
