"""python act.py <profile> step...  steps: x,y | r:x,y | dd:x,y | m:x,y | t:text | k:vk | c:ctrl+shift+80 | w:ms | wh:x,y,ticks | d:x1,y1,x2,y2 (drag) | h:x1,y1,x2,y2 (drag and hold) | u:x,y (let go) | z:w,h (window size) | active:1 (the app takes its window for the active one; only then it hears that a field was left) | s:name[@x,y,w,h] (screenshot, optional crop)"""
import os, sys, time, pathlib, window_driver as wd
P = pathlib.Path(sys.argv[1]); OUT = pathlib.Path(os.environ.get('E2E_SHOTS', P / 'shots')); OUT.mkdir(parents=True, exist_ok=True)
for _ in range(1200):
    if (P / 'pid').exists(): break
    time.sleep(.1)
w = wd.Win(int((P / 'pid').read_text())); n = lambda s: [int(v) for v in s.split(',')]
for a in sys.argv[2:]:
    k, _, v = a.partition(':')
    if not _: w.click(*n(a))
    elif k == 'r': w.click(*n(v), right=True)
    elif k == 'dd': w.click(*n(v), double=True)
    elif k == 'm': w.move(*n(v)); time.sleep(.7)
    elif k == 't': w.text(v)
    elif k == 'k': w.key(int(v))
    elif k == 'c': *m, vk = v.split('+'); w.key(int(vk), m)
    elif k == 'w': time.sleep(int(v) / 1000)
    elif k == 'wh': w.wheel(*n(v))
    elif k == 'd': w.drag(*n(v))
    elif k == 'h': w.drag(*n(v), drop=False)
    elif k == 'u': w.drop(*n(v))
    elif k == 'z': w.resize(*n(v))
    # Only the message: Windows makes no window active by it, so the keyboard of the user stays where it is.
    elif k == 'active': w.post(0x6, int(v), 0); time.sleep(.3)
    elif k == 's':
        name, _, box = v.partition('@'); time.sleep(.3); i = w.image()
        if box: x, y, ww, h = n(box); i = i.crop((x, y, x + ww, y + h))
        i.save(OUT / f'{name}.png')
print('hung' if w.hung() else 'ok')
