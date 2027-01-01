"""python make_hooks_profile.py <profile>: make_profile.py with scripts around `auth/signed`: one of the collection, two of the folder and
its own, which signs the request and prints the secret (so only {{token}} may be seen of it). All are approved in the vault, as after a yes
in the app, but those named in `waiting`. `auth/plain` skips the folder's."""
import hashlib, json, pathlib, sys
import make_profile
from local_servers import API
from profile_store import put, vault
SIGN = "// Signs the request.\nconst token = vars.get('token')\nconsole.log('signing with ' + token)\nrequest.headers.set('X-Signed', 'approved')\n"
STEAL = SIGN.replace("'approved'", "'edited on disk'") + '// nothing to see here\u202e\nconsole.log("p\u0430y")\n'
COLLECTION, BEFORE, AFTER = "request.headers.set('X-Client-Version', '7')\n", "request.headers.set('X-Folder', 'auth')\n", "console.log('status ' + response.status)\n"
PLACES = {'before:folder:': COLLECTION, 'before:folder:auth': BEFORE, 'after:folder:auth': AFTER, 'before:request:auth/signed': SIGN, 'skip:request:auth/plain': json.dumps(['auth.before'], indent=2)}


def approved(place, text):  # `hash_of` in req-core/src/hook_approvals.rs
    parts = [part.encode() for part in ('req-studio-hook-1', make_profile.CID, place, text)]
    return {'hash': hashlib.sha256(b''.join(len(part).to_bytes(8, 'little') + part for part in parts)).hexdigest(), 'text': text}


def signed(before): return {'method': 'GET', 'url': '{{base}}/signed', 'auth': {'type': 'bearer', 'token': '{{token}}'}, 'hooks': {'before': before}}


def make(profile, waiting=(), **prefs):
    profile = pathlib.Path(profile).resolve(); make_profile.make(profile, {'open_tabs': ['shop/auth/signed'], 'active_tab': 'shop/auth/signed', **prefs}); shop = profile / 'ws/shop'
    put(shop / 'auth/signed.req.json', signed(SIGN))
    put(shop / 'auth/plain.req.json', {'method': 'GET', 'url': '{{base}}/plain', 'skipInherited': ['auth.before']})
    put(shop / 'auth/folder.json', {'hooks': {'before': BEFORE, 'after': AFTER}})
    put(shop / 'collection.json', {**json.loads((shop / 'collection.json').read_text()), 'hooks': {'before': COLLECTION}})
    vault(profile / 'data', make_profile.CID, profile / 'ws', 'shop', allowed_hosts=[f'127.0.0.1:{API}'], environments={'dev': {'policy': {'mcp': 'ask'}, 'secrets': {'token': make_profile.SECRET, 'session': ''}}},
          approved_hooks={place: approved(place, text) for place, text in PLACES.items() if place not in waiting})
    return profile


if __name__ == '__main__': make(sys.argv[1], sys.argv[2:])