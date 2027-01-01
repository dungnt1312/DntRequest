"""python make_two_panel_profile.py <profile> [row|column|three]: panels in the present prefs format, with one request of every
kind for screenshots. Panel 1 = project ws, environment dev; panel 2 = the same project with staging, another host and
another secret; `three` adds the second project `billing`. `make_profile.py` stays with the old format: it tests the migration."""
import json, sys
from profile_store import put, vault
from local_servers import API, OTHER
import make_profile
STAGING_SECRET, BILLING_SECRET, BILLING_ID = 'st4ging-E2E-Value-8852', 'b1lling-E2E-Value-6604', 'e2e1' * 8


def panel(number, folder, collection, environment, tabs, active=None):
    project = {'dir': str(folder), 'environments': {collection: environment}, 'open_tabs': tabs, 'active_tab': active or tabs[0]}
    return {'id': number, 'project': project, 'request_share': None, 'side_by_side': False}


def split(axis, *parts):
    return {'split': {'axis': axis, 'parts': [{'share': 1 / len(parts), 'node': part} for part in parts]}}


def write_requests(ws):
    """One of every kind of body, rule and view, in the collection `shop`."""
    def request(name, **fields): put(ws / 'shop' / f'{name}.req.json', {'method': 'POST', 'url': '{{base}}/echo', **fields})
    pairs = lambda *names: [{'key': name, 'value': f'value of {name}'} for name in names]
    request('kinds/table', params=pairs('first', 'second', 'third'), headers=pairs('X-One', 'X-Two'))
    request('kinds/form', body={'type': 'form', 'fields': pairs('user', 'city', 'note')})
    request('kinds/multipart', body={'type': 'multipart', 'parts': [{'key': 'title', 'value': 'A picture'}, {'key': 'file', 'type': 'file', 'value': 'files/picture-of-the-day.png', 'content_type': 'image/png'}]})
    request('kinds/graphql', body={'type': 'graphql', 'query': 'query Orders($first: Int) {\n  orders(first: $first) { id total }\n}', 'variables': '{"first": 10}', 'operation_name': 'Orders'})
    request('kinds/rules', captures=[{'path': '$.access_token', 'into': 'session'}, {'from': 'header', 'path': 'X-Trace', 'regex': 'id=(.*)', 'into': 'trace', 'scope': 'run'}],
            assertions=[{'subject': 'status', 'operator': 'equals', 'expected': '200'}, {'subject': 'body', 'path': '$.user.name', 'operator': 'contains', 'expected': 'ann'}])
    request('kinds/events', method='GET', url='{{base}}/events')
    request('kinds/insecure', method='GET', settings={'verify_tls': False})
    put(ws / 'shop/kinds/socket.ws.json', {'url': f'ws://127.0.0.1:{API}/socket', 'headers': pairs('X-Client'), 'message': '{"hello": "world"}'})
    answer = {'status': 200, 'status_text': 'OK', 'headers': [['content-type', 'application/json'], ['x-request-id', '5f1c8d3e-1c35-4f0b-9d24-0d7b8f8c2f11']], 'body': '{"id": 1, "name": "ann"}', 'truncated': False, 'size_bytes': 24, 'elapsed_ms': 12}
    put(ws / 'shop/kinds/table.examples/Answer for a signed-in user.json', {'label': 'Answer for a signed-in user', 'saved_at_ms': 1798400000000, 'request': {'method': 'POST', 'url': '{{base}}/echo'}, 'response': answer})


def make(profile, shape='row', tabs=(('shop/orders', 'shop/metrics'), ('shop/orders', 'shop/auth/me')), **prefs):
    profile = make_profile.pathlib.Path(profile).resolve()
    make_profile.make(profile)
    ws, billing = profile / 'ws', profile / 'billing'
    write_requests(ws)
    variables = [{'key': 'base', 'value': f'http://127.0.0.1:{OTHER}'}, {'key': 'token', 'secret': True}, {'key': 'session', 'secret': True}]
    put(ws / 'shop/environments/staging.env.json', {'name': 'staging', 'variables': variables})
    environments = {'dev': {'policy': {'mcp': 'ask'}, 'secrets': {'token': make_profile.SECRET, 'session': ''}}, 'staging': {'policy': {'mcp': 'ask'}, 'secrets': {'token': STAGING_SECRET, 'session': ''}}}
    vault(profile / 'data', make_profile.CID, ws, 'shop', allowed_hosts=[f'127.0.0.1:{API}', f'127.0.0.1:{OTHER}'], environments=environments)
    put(billing / 'invoices/list.req.json', {'method': 'GET', 'url': '{{base}}/invoices', 'auth': {'type': 'bearer', 'token': '{{key}}'}})
    put(billing / 'invoices/collection.json', {'id': BILLING_ID, 'default_environment': 'live'})
    put(billing / 'invoices/environments/live.env.json', {'name': 'live', 'variables': [{'key': 'base', 'value': f'http://127.0.0.1:{OTHER}'}, {'key': 'key', 'secret': True}]})
    vault(profile / 'data', BILLING_ID, billing, 'invoices', allowed_hosts=[f'127.0.0.1:{OTHER}'], environments={'live': {'production': True, 'secrets': {'key': BILLING_SECRET}}})
    panels = [panel(1, ws, 'shop', 'dev', list(tabs[0])), panel(2, ws, 'shop', 'staging', list(tabs[1]))]
    layout = split('column' if shape == 'column' else 'row', {'panel': 1}, {'panel': 2})
    if shape == 'three':
        panels.append(panel(3, billing, 'invoices', 'live', ['invoices/list']))
        layout = split('row', {'panel': 1}, split('column', {'panel': 2}, {'panel': 3}))
    file = profile / 'data/ui-prefs.json'
    put(file, {**json.loads(file.read_text(encoding='utf8')), 'panels': {'panels': panels, 'layout': layout, 'focused': 1, 'next_id': 4}, **prefs})
    return profile


if __name__ == '__main__': make(*sys.argv[1:3])
