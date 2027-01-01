"""python make_profile.py <profile>: a fresh workspace with one collection, a known secret, and MCP server + fake AI provider switched on."""
import json, pathlib, shutil, sys
from profile_store import STRICT_MCP, make_strict, put, vault
from local_servers import API, LLM
from mcp_client import PORT, TOKEN
SECRET, PIN, CID = 's3cr3t-E2E-Value-7391', 'kilo7421', 'e2e0' * 8
# `policy`: who may send with dev. MCP asks, so that the checks of questions get some; {} is what the app has at first.
# strict: everything that can be asked about is, so that the checks of the stops have some; False is what a new profile is.
def make(P, prefs=None, policy={'mcp': 'ask'}, strict=True):
    P = pathlib.Path(P).resolve(); shutil.rmtree(P, ignore_errors=True); ws = P / 'ws'
    rq = lambda name, url, **k: put(ws / 'shop' / f'{name}.req.json', {'method': 'GET', 'url': '{{base}}' + url, **k})
    bearer = lambda v: {'type': 'bearer', 'token': '{{%s}}' % v}
    rq('orders', '/orders', auth=bearer('token'), headers=[{'key': 'X-Client', 'value': 'desktop'}])
    rq('metrics', '/metrics'); rq('auth/login', '/login', method='POST'); rq('auth/me', '/me', auth=bearer('session'))
    for n in ('big', 'utf8', 'html', 'html-latin1', 'binary', 'badutf8', 'empty', '204', 'slow', 'cookies'): rq(f'odd/{n}', f'/{n}')
    rq('odd/redirects', '/hop/4')
    rq('smoke/one', '/one', auth=bearer('token'), assertions=[{'subject': 'status', 'operator': 'equals', 'expected': '200'}]); rq('smoke/two', '/two')
    put(ws / 'shop/collection.json', {'id': CID, 'default_environment': 'dev'})
    put(ws / 'shop/environments/dev.env.json', {'name': 'dev', 'variables': [{'key': 'base', 'value': f'http://127.0.0.1:{API}'}, {'key': 'token', 'secret': True}, {'key': 'session', 'secret': True}, {'key': 'pin', 'secret': True}]})
    vault(P / 'data', CID, ws, 'shop', allowed_hosts=[f'127.0.0.1:{API}'], environments={'dev': {'policy': policy, 'secrets': {'token': SECRET, 'session': '', 'pin': PIN}}})
    put(P / 'data/ui-prefs.json', {'dark': True, 'workspace_dir': str(ws), 'mcp_server_enabled': True, 'mcp_server_port': PORT, 'mcp_server_token': TOKEN, 'environments': {'shop': 'dev'}, 'open_tabs': ['shop/orders'], 'active_tab': 'shop/orders', **({'mcp_permissions': STRICT_MCP} if strict else {}), **(prefs or {})})
    if strict: make_strict(P / 'data')
    put(P / 'data/llm-settings.json', {'base_url': f'http://127.0.0.1:{LLM}/v1', 'model': 'fake-model', 'api_key': 'sk-e2e-provider-key'})
    put(P / 'llm-script.json', {})
if __name__ == '__main__': make(sys.argv[1])
