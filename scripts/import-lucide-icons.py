"""python scripts/import-lucide-icons.py: fills crates/req-app/assets/icons/app with the Lucide icons the app uses, taken from
the gpui-kit-assets crate in the cargo registry (nothing is downloaded). To use another icon, add a line to ICONS and run it.
The window-*.svg files (caption buttons, 10 px glyphs of Windows) are not from Lucide and stay as they are."""
import pathlib, re

ROOT = pathlib.Path(__file__).resolve().parents[1]
OUT = ROOT / 'crates/req-app/assets/icons/app'
# Name in the app (what it means there) -> Lucide name.
ICONS = {
    'activity': 'activity', 'alert-circle': 'circle-alert', 'arrow-left': 'arrow-left', 'bell': 'bell', 'bot': 'bot', 'bulk-edit': 'text-align-start', 'certificate': 'award', 'chart': 'chart-column',
    'chat': 'message-square', 'check': 'check', 'chevron-down': 'chevron-down', 'chevron-right': 'chevron-right', 'chevron-up': 'chevron-up', 'chevrons-right': 'chevrons-right',
    'clock': 'clock', 'close': 'x', 'code': 'code-xml', 'columns': 'columns-2', 'copy': 'copy', 'description': 'notepad-text', 'download': 'download', 'edit': 'pencil',
    'external-link': 'external-link', 'eye': 'eye', 'eye-off': 'eye-off', 'file-text': 'file-text', 'folder': 'folder',
    'folder-open': 'folder-open', 'folder-plus': 'folder-plus', 'globe': 'globe', 'grip': 'grip-vertical', 'image': 'image', 'import': 'import', 'info': 'info',
    'keyboard': 'keyboard', 'line-numbers': 'list-ordered', 'list': 'list', 'lock': 'lock', 'moon': 'moon', 'more': 'ellipsis', 'play': 'play', 'plug': 'plug',
    'plus': 'plus', 'profiles': 'layers', 'refresh': 'refresh-cw', 'search': 'search', 'send': 'send', 'server': 'server', 'settings': 'settings', 'shield': 'shield', 'sparkles': 'wand-sparkles',
    'shortcut': 'monitor-up', 'split-down': 'panel-bottom', 'split-right': 'panel-right', 'stop': 'square', 'storage': 'database', 'sun': 'sun', 'terminal': 'terminal', 'text': 'type', 'trash': 'trash', 'wrap': 'text-wrap',
}


def main():
    crates = sorted((pathlib.Path.home() / '.cargo/registry/src').glob('*/gpui-kit-assets-*'))
    if not crates:
        raise SystemExit('gpui-kit-assets is not in the cargo registry: run `cargo fetch` first')
    source = crates[-1]
    for old in OUT.glob('*.svg'):
        if not old.name.startswith('window-'):
            old.unlink()
    for name, lucide in ICONS.items():
        svg = (source / 'assets/icons' / f'{lucide}.svg').read_text('utf-8')
        if 'viewBox="0 0 24 24"' not in svg or 'stroke-width="2"' not in svg:
            raise SystemExit(f'{lucide}.svg is not a plain Lucide icon')
        # One line per file.
        svg = re.sub(r'\s+', ' ', svg).replace('> <', '><').replace(' >', '>').strip()
        (OUT / f'{name}.svg').write_text(svg + '\n', 'utf-8', newline='\n')
    (OUT / 'LICENSE-LUCIDE').write_text((source / 'LICENSE-LUCIDE').read_text('utf-8'), 'utf-8', newline='\n')
    print(f'{len(ICONS)} icons from {source.name}')


if __name__ == '__main__':
    main()
