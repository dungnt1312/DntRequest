"""Finds, drives and captures the off-screen debug window by posted messages only (never the real mouse, keyboard or clipboard)."""
import ctypes as C, ctypes.wintypes as W, sys, time
from PIL import Image
U, G, K = C.WinDLL('user32'), C.WinDLL('gdi32'), C.WinDLL('kernel32')
U.SetProcessDpiAwarenessContext.argtypes = [C.c_void_p]; U.SetProcessDpiAwarenessContext(C.c_void_p(-4))
PROC = C.WINFUNCTYPE(W.BOOL, W.HWND, W.LPARAM)
U.PostMessageW.argtypes = [W.HWND, W.UINT, W.WPARAM, W.LPARAM]
U.SendMessageTimeoutW.argtypes = [W.HWND, W.UINT, W.WPARAM, W.LPARAM, W.UINT, W.UINT, C.c_void_p]
U.GetWindowDC.restype = W.HDC; U.GetWindowDC.argtypes = [W.HWND]; U.ReleaseDC.argtypes = [W.HWND, W.HDC]
G.CreateCompatibleDC.restype = W.HDC; G.CreateCompatibleDC.argtypes = [W.HDC]
G.CreateCompatibleBitmap.restype = W.HBITMAP; G.CreateCompatibleBitmap.argtypes = [W.HDC, C.c_int, C.c_int]
G.SelectObject.argtypes = [W.HDC, W.HGDIOBJ]; G.DeleteObject.argtypes = [W.HGDIOBJ]; G.DeleteDC.argtypes = [W.HDC]
G.GetDIBits.argtypes = [W.HDC, W.HBITMAP, W.UINT, W.UINT, C.c_void_p, C.c_void_p, W.UINT]
U.PrintWindow.argtypes = [W.HWND, W.HDC, W.UINT]
U.IsHungAppWindow.argtypes = [W.HWND]

def windows(pid):
    out = []
    def each(h, _):
        q = W.DWORD(); U.GetWindowThreadProcessId(h, C.byref(q))
        if q.value == pid and U.IsWindowVisible(h):
            r = W.RECT(); U.GetWindowRect(h, C.byref(r))
            if r.right - r.left > 1 and r.bottom - r.top > 1: out.append((h, r))
        return True
    U.EnumWindows(PROC(each), 0)
    return out

def on_screen(pid):
    x, y, w, h = (U.GetSystemMetrics(i) for i in (76, 77, 78, 79))
    return any(r.right > x and r.left < x + w and r.bottom > y and r.top < y + h for _, r in windows(pid))

# Shift, Ctrl and Alt, also the left and right ones, and the Windows keys.
MODIFIERS = (0x10, 0x11, 0x12, *range(0xA0, 0xA6), 0x5B, 0x5C)
def key_state(): now = (C.c_ubyte * 256)(); U.GetKeyboardState(now); return now
def is_held(state): now = key_state(); return not any((now[x] ^ state[x]) & 0x80 for x in MODIFIERS)
def hold(state, seconds):
    """Keeps the modifiers of `state` in the key state of the attached thread."""
    until = time.perf_counter() + seconds
    while time.perf_counter() < until:
        if not is_held(state): U.SetKeyboardState(state)
        time.sleep(.001)

class Win:
    def __init__(self, pid):
        self.pid = pid
        self.h = max(windows(pid), key=lambda e: (e[1].right - e[1].left) * (e[1].bottom - e[1].top))[0]
    def post(self, msg, w, l): U.PostMessageW(self.h, msg, w, l)
    def answer(self): U.SendMessageTimeoutW(self.h, 0, 0, 0, 0, 10000, None)  # Waits until the app looks for messages.
    @staticmethod
    def at(x, y): return (y << 16) | (x & 0xffff)
    def move(self, x, y): self.post(0x200, 0, self.at(x, y)); time.sleep(.12)
    def click(self, x, y, right=False, double=False):
        self.move(x, y); d, u, b = (0x204, 0x205, 2) if right else (0x201, 0x202, 1)
        # GPUI counts the presses itself and does not know WM_LBUTTONDBLCLK.
        for _ in range(2 if double else 1): self.post(d, b, self.at(x, y)); time.sleep(.06); self.post(u, 0, self.at(x, y)); time.sleep(.04)
        time.sleep(.3)
    def drag(self, x1, y1, x2, y2, drop=True):
        self.move(x1, y1); self.post(0x201, 1, self.at(x1, y1)); time.sleep(.08)
        for i in range(1, 11): self.post(0x200, 1, self.at(x1 + (x2 - x1) * i // 10, y1 + (y2 - y1) * i // 10)); time.sleep(.04)
        time.sleep(.3)
        if drop: self.drop(x2, y2)
    def drop(self, x, y): self.post(0x202, 0, self.at(x, y)); time.sleep(.3)
    def resize(self, w, h):
        # The right edge stays: growing to the right would reach the monitors. Neither raised nor activated.
        r = W.RECT(); U.GetWindowRect(self.h, C.byref(r)); U.SetWindowPos(self.h, 0, r.right - w, r.top, w, h, 0x14); time.sleep(.8)
    def text(self, s):
        for c in s: self.post(0x102, ord(c), 1); time.sleep(.012)
        time.sleep(.3)
    def key(self, vk, mods=()):
        # The key state of the app's own thread is set while it handles the key; the real keyboard is not touched. But Windows brings what the
        # user pressed meanwhile in another window into that state when the thread next looks for input, so Ctrl+Enter could arrive as Enter.
        # So the app takes that in first, and what is left is less than a millisecond; a change in it is told, not hidden.
        me = K.GetCurrentThreadId(); t = U.GetWindowThreadProcessId(self.h, None); m = W.MSG(); U.PeekMessageW(C.byref(m), 0, 0, 0, 0)
        if not U.AttachThreadInput(me, t, True): raise SystemExit('cannot attach to the app window')
        try:
            U.PeekMessageW(C.byref(m), 0, 0, 0, 0); none = key_state()
            for x in MODIFIERS: none[x] = 0
            held = (C.c_ubyte * 256)(*none)
            for x in mods: held[{'ctrl': 0x11, 'shift': 0x10, 'alt': 0x12}[x]] = 0x80
            for _ in range(20):
                # Only a key message makes Windows bring the change in: first one that the app ignores, VK_PACKET let go.
                U.SetKeyboardState(held); self.post(0x101, 0xE7, 0xC0000001); self.answer(); self.answer()
                if is_held(held): break
            self.post(0x100, vk, 1 | (U.MapVirtualKeyW(vk, 0) << 16))
            # The first answer can come just before the app takes the key, the second one only after it was handled.
            self.answer(); self.answer()
            if not is_held(held): print(f'note  the user pressed a modifier in the moment of key {vk} {mods}: it may have arrived with other modifiers', file=sys.stderr, flush=True)
            hold(held, .35 if mods else .05)
            self.post(0x101, vk, 0xC0000001); hold(held, .08); U.SetKeyboardState(none)
        finally: U.AttachThreadInput(me, t, False)
        time.sleep(.2)
    def wheel(self, x, y, ticks):
        r = W.RECT(); U.GetWindowRect(self.h, C.byref(r)); self.move(x, y)
        for _ in range(abs(ticks)):
            self.post(0x20A, ((-120 if ticks > 0 else 120) << 16) & 0xffffffff, (((r.top + y) & 0xffff) << 16) | ((r.left + x) & 0xffff)); time.sleep(.05)
        time.sleep(.4)
    def hung(self): return bool(U.IsHungAppWindow(self.h))
    def image(self):
        r = W.RECT(); U.GetWindowRect(self.h, C.byref(r)); w, h = r.right - r.left, r.bottom - r.top
        dc = U.GetWindowDC(self.h); mem = G.CreateCompatibleDC(dc); bmp = G.CreateCompatibleBitmap(dc, w, h); old = G.SelectObject(mem, bmp)
        U.PrintWindow(self.h, mem, 2); G.SelectObject(mem, old)
        head = (C.c_uint32 * 10)(40, w, (-h) & 0xffffffff, 1 | (32 << 16), 0, 0, 0, 0, 0, 0); buf = C.create_string_buffer(w * h * 4)
        G.GetDIBits(mem, bmp, 0, h, buf, head, 0); G.DeleteObject(bmp); G.DeleteDC(mem); U.ReleaseDC(self.h, dc)
        return Image.frombuffer('RGB', (w, h), buf, 'raw', 'BGRX', 0, 1)
