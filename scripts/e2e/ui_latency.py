"""python ui_latency.py <profile> <seconds>: the longest time the UI thread left a message unanswered."""
import ctypes as C, ctypes.wintypes as W, pathlib, sys, time, window_driver as wd
w = wd.Win(int((pathlib.Path(sys.argv[1]) / 'pid').read_text())); F = wd.U.SendMessageTimeoutW; F.argtypes = [W.HWND, W.UINT, W.WPARAM, W.LPARAM, W.UINT, W.UINT, C.c_void_p]
end, top, r = time.time() + float(sys.argv[2]), [], C.c_size_t()
while time.time() < end:
    t = time.time(); F(w.h, 0, 0, 0, 0, 20000, C.byref(r)); top.append(time.time() - t); time.sleep(.01)
print('longest UI pauses ms', [round(x * 1000) for x in sorted(top)[-5:]])
