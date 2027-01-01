"""python check_agent_organising_tools.py <empty folder>: the debug app off-screen; an agent sets a folder color that the
tree shows, orders a folder, rewrites rows without losing their descriptions, keeps a logged answer as an example,
searches (a piece of a secret finds nothing), lists the trash and reads one row of the log. Called by check_flows.py."""
import json, pathlib, subprocess, sys, threading, time
import make_profile
from mcp_client import Agent
from PIL import Image
HERE = pathlib.Path(__file__).resolve().parent
# Keys count only after a pause of a second with the question on screen, and Enter some time after the choice.
ALLOW, DENY = ('w:900', 'k:9', 'w:700', 'k:13'), ('w:900', 'k:27')
SECRET = make_profile.SECRET


def colored(before, after, width=330):
    """How many pixels of the tree are green in the second picture only."""
    def green(path):
        image = Image.open(path).convert('RGB').crop((0, 0, width, 1000))
        return {n for n, (r, g, b) in enumerate(zip(*[iter(image.tobytes())] * 3)) if g > r + 40 and g > b + 25}
    return len(green(after) - green(before))


def check(folder, expect):
    P = pathlib.Path(folder).resolve(); make_profile.make(P, {'mcp_permissions': {'read': 'allow', 'write': 'ask', 'send': 'allow', 'delete': 'ask'}}); shop = P / 'ws/shop'
    def act(*steps): time.sleep(1.2); subprocess.run([sys.executable, HERE / 'act.py', P, *steps], check=True, stdout=subprocess.DEVNULL)
    def asked(tool, keys=ALLOW, shot=None, **args):
        out = []; t = threading.Thread(target=lambda: out.append(agent.call(tool, **args))); t.start()
        act(*(['w:500', f's:{shot}'] if shot else []), *keys); t.join(90); return out[0] if out else ''
    def read(tool, **args):
        text = agent.call(tool, **args)
        try: return json.loads(text)
        except ValueError: return {}
    def rows(name): return json.loads((shop / f'{name}.req.json').read_text(encoding='utf8'))
    app = subprocess.Popen([sys.executable, HERE / 'app_daemon.py', P])
    try:
        act('w:1500', 's:tree-before'); agent = Agent(P)
        colors = P / 'data/folder-colors.json'
        asked('save_folder_settings', DENY, 'color-question', path='shop/odd', settings={'color': 'Green'})
        expect('a no to a color sets none', not colors.exists() or 'Green' not in colors.read_text())
        told = asked('save_folder_settings', path='shop/odd', settings={'color': 'green'})
        act('w:1200', 's:tree-with-color')
        expect('a color an agent sets is kept in the data folder only', 'Green' in colors.read_text() and not (shop / 'odd/folder.json').exists() and 'Green' in told)
        expect('the tree shows it', colored(P / 'shots/tree-before.png', P / 'shots/tree-with-color.png') > 20)
        expect('agents read it', read('read_folder_settings', path='shop/odd').get('settings', {}).get('color') == 'Green' and '"Green"' in agent.call('list_items'))
        expect('an unknown color is refused with the names', 'Purple' in asked('save_folder_settings', path='shop/odd', settings={'color': 'Mauve'}))

        asked('order_items', shot='order-question', parent='shop/smoke', names=['two', 'one'])
        act('w:600', 's:tree-ordered')
        order = json.loads((shop / 'smoke/order.json').read_text()) if (shop / 'smoke/order.json').exists() else []
        expect('a folder is ordered in one call', json.dumps(order).find('two') < json.dumps(order).find('one') and 'two' in json.dumps(order))

        described = [{'key': 'page', 'value': '1', 'description': 'Which page'}, {'key': 'size', 'value': '10', 'description': 'Rows per page'}]
        asked('save_request', path='shop/metrics', request={'params': described})
        asked('save_request', path='shop/metrics', request={'params': [{'key': 'page', 'value': '2'}, {'key': 'size', 'value': '10', 'description': 'Rows'}]})
        expect('descriptions survive a rewrite', [(row['value'], row.get('description')) for row in rows('metrics')['params']] == [('2', 'Which page'), ('10', 'Rows')])

        asked('send_request', path='shop/orders')
        row = (read('query_request_log', limit=1).get('rows') or [{}])[0]
        whole = agent.call('query_request_log', id=row.get('id'))
        expect('a row of the log is read in full, without credentials', '"request_headers"' in whole and 'X-Client' in whole and '"response_body"' in whole and SECRET not in whole)
        told = asked('save_response_example', path='shop/orders', label='from the log', from_log=row.get('id'), note='A real answer')
        example = shop / 'orders.examples/from the log.json'
        text = example.read_text(encoding='utf8') if example.exists() else ''
        expect('a logged answer becomes an example, secret by name', '"saved": true' in told and '{{token}}' in text and 'A real answer' in text and SECRET not in text)
        expect('examples are listed with status and note', '"note"' in agent.call('list_response_examples', path='shop/orders'))

        # Pasted into a file by hand, and gone before the scan for secrets.
        pasted = shop / 'pasted.req.json'
        pasted.write_text(json.dumps({'method': 'GET', 'url': '{{base}}/pasted', 'headers': [{'key': 'X-Pasted', 'value': SECRET}]}))
        found = [read('search_requests', text=piece).get('hits') for piece in (SECRET[:6], SECRET[4:12], SECRET[-6:])]
        seen = agent.call('search_requests', text='X-Pasted')
        pasted.unlink()
        expect('a piece of a secret finds nothing', found == [[], [], []] and '{{token}}' in seen and SECRET[:6] not in seen)
        hits = read('search_requests', text='/orders', path='shop').get('hits') or []
        expect('a text is found with its place', any(hit['path'] == 'shop/orders' and hit['field'] == 'url' for hit in hits))

        asked('delete_item', shot='delete-question', path='shop/odd/slow')
        expect('a deleted request is gone', not (shop / 'odd/slow.req.json').exists())
        trash = read('list_trash').get('items') or [{}]
        expect('the trash is listed', trash[0].get('path') == 'shop/odd/slow' and trash[0].get('kind') == 'request')
        asked('restore_item', trash_id=trash[0].get('trash_id'))
        expect('and its id brings the request back', (shop / 'odd/slow.req.json').exists())
        expect('the open project is listed', (read('list_projects').get('projects') or [{}])[0].get('current') is True)
    finally: (P / 'stop').touch(); app.wait(40)
    scan = subprocess.run([sys.executable, HERE / 'secret_scan.py', P], capture_output=True, text=True).stdout; print(scan.strip())
    expect('organising tools: no secret anywhere', scan.strip().endswith(' 0 hits'))
    expect('organising tools: no panic', 'panicked' not in (P / 'app.log').read_text(errors='replace'))


if __name__ == '__main__':
    failed = []
    def expect(name, ok): print('ok   ' if ok else 'FAIL ', name); failed.extend([] if ok else [name])
    check(sys.argv[1], expect); sys.exit(bool(failed))
