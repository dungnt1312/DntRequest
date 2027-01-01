"""Makes and reads isolated profiles. DPAPI only for vaults inside the profile folder given."""
import ctypes as C, ctypes.wintypes as W, json, os, pathlib
class B(C.Structure): _fields_ = [('n', W.DWORD), ('p', C.POINTER(C.c_char))]
def _dp(name, data):
    b = C.create_string_buffer(data, len(data)); i, o = B(len(data), C.cast(b, C.POINTER(C.c_char))), B()
    if not getattr(C.windll.crypt32, name)(C.byref(i), None, None, None, None, 1, C.byref(o)): raise OSError(name)
    return C.string_at(o.p, o.n)
protect, unprotect = (lambda d: _dp('CryptProtectData', d)), (lambda d: _dp('CryptUnprotectData', d))
def read_vaults(data): return {f.stem: json.loads(unprotect(f.read_bytes())) for f in (pathlib.Path(data) / 'vault').glob('*.vault')}
def put(path, value): path.parent.mkdir(parents=True, exist_ok=True); path.write_text(value if isinstance(value, str) else json.dumps(value, indent=2, ensure_ascii=False), encoding='utf8')
KINDS = ('captures', 'hook_writes', 'schedules', 'command_line', 'secret_values', 'moved_requests', 'hooks')
STRICT_MCP = {'read': 'allow', 'write': 'ask', 'send': 'allow', 'delete': 'deny'}
# Settings > Permissions > Strict, as the app stores it. Without this file (and the two others) a profile is relaxed.
def make_strict(data):
    f = pathlib.Path(data) / 'vault/agent-approvals.dat'; f.parent.mkdir(parents=True, exist_ok=True)
    f.write_bytes(protect(json.dumps({'approvals': {kind: 'ask' for kind in KINDS}}).encode())); put(pathlib.Path(data) / 'chat-preferences.json', {'review_changes': True})
def vault(data, cid, ws, folder, **more):
    f = pathlib.Path(data) / 'vault' / f'{cid}.vault'; f.parent.mkdir(parents=True, exist_ok=True)
    f.write_bytes(protect(json.dumps({'workspace_root': '\\\\?\\' + os.path.realpath(ws), 'folder': folder, **more}).encode()))
