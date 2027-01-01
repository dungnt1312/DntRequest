"""python secret_scan.py <profile> [more values]: looks for secret values in everything the app wrote or answered.
Skips what the test servers themselves logged; vault files are DPAPI blobs, so a hit there would be plain text on disk."""
import base64, pathlib, re, sys
P = pathlib.Path(sys.argv[1]); values = ['s3cr3t-E2E-Value-7391', 'sk-e2e-provider-key', 'kilo7421', *sys.argv[2:]]
SKIP = {'api.jsonl', 'profile.txt'}; hits = files = 0
for f in P.rglob('*'):
    if not f.is_file() or f.name in SKIP: continue
    data = f.read_bytes(); files += 1
    if f.name == 'llm.jsonl': data = re.sub(rb'"auth": "Bearer [^"]*"', b'', data)
    for v in values:
        for form in (v.encode(), v.encode('utf-16le'), base64.b64encode(v.encode())[:-4]):
            if form in data: hits += 1; print('HIT', v[:6] + '...', f.relative_to(P), form in data and data.count(form))
print(f'{files} files scanned, {hits} hits')
