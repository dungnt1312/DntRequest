"""python check_bulk_and_examples.py <empty folder>: the debug app off-screen; an agent writes many requests with one
question, imports a Postman collection and proposes a response example; the user saves one of a real answer, renames it
and deletes one. No secret is anywhere on disk or in an answer. Called by check_flows.py."""
import json, pathlib, subprocess, sys, threading, time
import make_profile
from mcp_client import Agent
HERE = pathlib.Path(__file__).resolve().parent
# Keys count only after a pause of a second with the question on screen, and Enter some time after the choice.
ALLOW, DENY = ('w:900', 'k:9', 'w:700', 'k:13'), ('w:900', 'k:27')
LITERAL = 'imported-literal-5521'


def postman():
    request = lambda name, method, url, **more: {'name': name, 'request': {'method': method, 'url': url, 'header': [{'key': 'X-Api-Key', 'value': LITERAL}]}, **more}
    answer = {'name': 'found', 'code': 200, 'status': 'OK', 'header': [{'key': 'Content-Type', 'value': 'application/json'}], 'body': json.dumps({'id': 1, 'access_token': LITERAL})}
    return {'info': {'name': 'Pets', 'schema': 'https://schema.getpostman.com/json/collection/v2.1.0/collection.json'},
            'item': [{'name': 'pets', 'item': [request('list', 'GET', 'https://pets.test/pets', response=[answer]), request('add', 'POST', 'https://pets.test/pets', event=[{'listen': 'test', 'script': {'exec': ['pm.test("secret script")']}}])]}]}


def check(folder, expect):
    P = pathlib.Path(folder).resolve(); make_profile.make(P); shop = P / 'ws/shop'
    def act(*steps): time.sleep(1.2); subprocess.run([sys.executable, HERE / 'act.py', P, *steps], check=True, stdout=subprocess.DEVNULL)
    def asked(tool, keys, shot=None, **args):
        out = []; t = threading.Thread(target=lambda: out.append(agent.call(tool, **args))); t.start()
        act(*(['w:500', f's:{shot}'] if shot else []), *keys); t.join(90); return out[0] if out else ''
    def files(): return {str(f.relative_to(P / 'ws')): f.read_bytes() for f in (P / 'ws').rglob('*') if f.is_file()}
    app = subprocess.Popen([sys.executable, HERE / 'app_daemon.py', P])
    try:
        act('w:1500'); agent = Agent(P); before = files()
        requests = [{'path': f'shop/users/{name}', 'request': {'method': method, 'url': '{{base}}/users' + url, 'auth': {'type': 'bearer', 'token': '{{token}}'}}}
                    for name, method, url in (('list', 'GET', ''), ('add', 'POST', ''), ('read', 'GET', '/1'), ('change', 'PUT', '/1'), ('remove', 'DELETE', '/1'))]
        batch = {'requests': [*requests, {'path': 'shop/orders', 'request': {'method': 'PATCH'}}], 'folders': ['shop/later']}
        expect('a no to a batch writes nothing', 'refused by the user' in asked('save_requests', DENY, 'batch-question', **batch) and files() == before)
        expect('a yes writes the batch', '"created": 5' in asked('save_requests', ALLOW, **batch) and len(list((shop / 'users').glob('*.req.json'))) == 5 and (shop / 'later').is_dir())
        told = asked('import_collection', ALLOW, 'import-question', text=json.dumps(postman()))
        texts = b''.join(files().values()).decode('utf8')
        expect('a Postman text becomes a collection', '"collection": "Pets"' in told and (P / 'ws/Pets/pets/add.req.json').exists())
        expect('its literal is in the vault only, its script is told to nobody', LITERAL not in told + texts and 'secret script' not in told)
        expect('its example came along', '"found"' in agent.call('list_response_examples', path='Pets/pets/list'))
        told = asked('save_response_example', ALLOW, 'example-question', path='shop/orders', label='not found', status=404, status_text='Not Found', body='{"error": "no such order"}', note='From the API docs')
        expect('an agent proposes an example', '"saved": true' in told and (shop / 'orders.examples/not found.json').exists())
        # The user: sends, saves the answer, changes its name and note, looks at the list.
        act('c:ctrl+13', 'w:2500', 's:response-with-example-button')
        act('c:ctrl+shift+80', 'w:400', 't:Save response as example', 'k:13', 'w:900', 'c:ctrl+65', 't:orders of ann', 'k:9', 't:A real answer', 'w:300', 's:example-form', 'k:13', 'w:1500')
        saved = shop / 'orders.examples/orders of ann.json'
        text = saved.read_text(encoding='utf8') if saved.exists() else ''
        expect('the answer is saved with name and note, secret by name', 'A real answer' in text and '{{token}}' in text and make_profile.SECRET not in text)
        # The list is reached from the menu above the response; positions in the 1500 x 1000 window.
        act('1467,578', 'w:500', 's:response-menu', '1340,633', 'w:900', 's:example-list')
        act('1430,615', 'w:500', 'k:35', 't: (404)', 'w:300', 's:example-rename', 'k:13', 'w:900')
        expect('an example is renamed', (shop / 'orders.examples/not found (404).json').exists() and not (shop / 'orders.examples/not found.json').exists())
        act('500,615', 'w:700', 's:example-open', '1467,578', 'w:900', 's:example-list-after-delete')
        expect('and deleted', not (shop / 'orders.examples/not found (404).json').exists() and saved.exists())
    finally: (P / 'stop').touch(); app.wait(40)
    scan = subprocess.run([sys.executable, HERE / 'secret_scan.py', P, LITERAL], capture_output=True, text=True).stdout; print(scan.strip())
    expect('batch, import and examples: no secret anywhere', scan.strip().endswith(' 0 hits'))
    expect('batch, import and examples: no panic', 'panicked' not in (P / 'app.log').read_text(errors='replace'))


if __name__ == '__main__':
    failed = []
    def expect(name, ok): print('ok   ' if ok else 'FAIL ', name); failed.extend([] if ok else [name])
    check(sys.argv[1], expect); sys.exit(bool(failed))
