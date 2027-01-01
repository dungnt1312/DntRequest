"""A profile as the first v0.2 build (c477239) left it, with leftovers of v0.1 (workspace environments, history.jsonl)."""
import json, pathlib, shutil, sqlite3, subprocess, sys, time
from profile_store import put, vault
from local_servers import API, LLM
P = pathlib.Path(sys.argv[1]).resolve(); shutil.rmtree(P, ignore_errors=True); ws = P / 'ws'; now = int(time.time() * 1000); CID = '01d0' * 8
REPO = pathlib.Path(__file__).resolve().parents[2]
src = subprocess.run(['git', 'show', 'c477239:crates/req-core/src/request_log_schema.rs'], cwd=REPO, capture_output=True, text=True, encoding='utf8').stdout
(P / 'data').mkdir(parents=True); db = sqlite3.connect(P / 'data/monitor.sqlite'); db.execute('PRAGMA auto_vacuum=INCREMENTAL'); db.execute('PRAGMA journal_mode=WAL')
db.executescript(src.split('const SCHEMA: &str = "', 1)[1].split('";', 1)[0])
for i in range(30):
    db.execute('insert into request_log(at_ms,caller,collection,item_path,environment,method,url,host,status,outcome,duration_ms,request_bytes,response_bytes,body_truncated,request_headers,response_headers,response_body) values(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)',
      (now - 3600000 * 3 + i * 60000, 'user', 'shop', 'shop/metrics', 'dev', 'GET', f'http://127.0.0.1:{API}/metrics', '127.0.0.1', 200, 'ok', 10 + i, 0, 40, 0, '[]', '[]', json.dumps({'queue': {'depth': i}})))
db.commit(); db.close()
rq = lambda c, name, url, **k: put(ws / c / f'{name}.req.json', {'method': 'GET', 'url': url, **k})
rq('shop', 'metrics', '{{base}}/metrics'); rq('shop', 'login', '{{base}}/login', method='POST', captures=[{'path': '$.access_token', 'into': 'token'}])
rq('legacy', 'ping', 'http://127.0.0.1:%d/ping?k={{old_key}}' % API)
put(ws / 'shop/collection.json', {'id': CID, 'default_environment': 'dev'})
put(ws / 'shop/environments/dev.env.json', {'name': 'dev', 'variables': [{'key': 'base', 'value': f'http://127.0.0.1:{API}'}, {'key': 'token', 'secret': True}]})
put(ws / 'shop/dashboards/depth.panel.json', {'title': 'Depth', 'request': 'shop/metrics', 'environment': 'dev', 'refresh_minutes': 5, 'rule': {'value': '$.queue.depth'}, 'chart': 'stat'})
put(ws / 'shop/dashboards/checks.json', {'checks': [{'request': 'shop/metrics', 'environment': 'dev', 'every_minutes': 1}]})
job = {'environment': 'dev', 'every_minutes': 1, 'fingerprint': 'ab' * 32}
vault(P / 'data', CID, ws, 'shop', allowed_hosts=[f'127.0.0.1:{API}'], environments={'dev': {'production': False, 'policy': {}, 'secrets': {'token': 's3cr3t-E2E-Value-7391'}}}, capture='all', captured_fields=[],
      schedules={'check:metrics': job, 'panel:depth': {**job, 'every_minutes': 5}, 'cli:dev/': job})
put(ws / 'environments/old.env.json', {'name': 'old', 'variables': [{'key': 'old_key', 'value': 'old-secret-value-4455', 'secret': True}]})
put(P / 'data/history.jsonl', json.dumps({'at_unix_ms': now - 86400000 * 2, 'doc': {'method': 'GET', 'url': f'http://127.0.0.1:{API}/ping?k=old-secret-value-4455'}, 'source_path': 'legacy/ping', 'status': 200, 'elapsed_ms': 7}) + '\n')
put(P / 'data/ui-prefs.json', {'dark': True, 'workspace_dir': str(ws), 'environment': 'old', 'open_tabs': ['shop/login'], 'active_tab': 'shop/login', 'monitor_range': '24h'})
put(P / 'data/chats/1798400000000.json', {'id': '1798400000000', 'title': 'Old chat', 'updated_ms': now - 86400000, 'messages': [{'role': 'user', 'content': 'hi'}], 'entries': [{'User': {'text': 'hi', 'images': 0}}, {'Assistant': 'hello'}]})
put(P / 'llm-script.json', {})
