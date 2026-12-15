#!/usr/bin/env python3
"""Collect published notices for the locked native release dependency graph."""
import json
from pathlib import Path
import subprocess
import sys


def main():
    target = next(line.split(': ', 1)[1] for line in subprocess.check_output(
        ['rustc', '-vV'], text=True).splitlines() if line.startswith('host: '))
    metadata = json.loads(subprocess.check_output([
        'cargo', 'metadata', '--locked', '--format-version', '1',
        '--filter-platform', target], text=True))
    nodes = {node['id']: node for node in metadata['resolve']['nodes']}
    pending = [metadata['resolve']['root']]
    included = set()
    while pending:
        key = pending.pop()
        if key in included:
            continue
        included.add(key)
        pending.extend(dep['pkg'] for dep in nodes[key]['deps'] if any(
            kind['kind'] in (None, 'build') for kind in dep['dep_kinds']))
    packages = sorted((p for p in metadata['packages'] if p['id'] in included
                       and p.get('source')), key=lambda p: (p['name'], p['version']))
    entries = []
    apache = None
    for package in packages:
        root = Path(package['manifest_path']).parent.resolve()
        paths = {p for p in root.rglob('*') if p.is_file()
                 and len(p.relative_to(root).parts) <= 3
                 and p.name.upper().startswith((
                     'LICENSE', 'LICENCE', 'COPYING', 'NOTICE', 'COPYRIGHT', 'UNLICENSE'))}
        if package.get('license_file'):
            paths.add(root / package['license_file'])
        notices = []
        for path in sorted(paths):
            if not path.resolve().is_relative_to(root):
                raise RuntimeError('Notice escapes package: ' + package['name'])
            text = path.read_text(encoding='utf-8')
            notices.append((str(path.relative_to(root)), text))
            if 'apache' in path.name.lower() and (
                    'TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION' in text):
                apache = text
        entries.append((package, notices))
    output = [
        'cpgit third-party dependency notices\n',
        'Locked native target: ' + target + '\n',
        'Includes runtime and build-time dependencies; not every listed package\n'
        'is incorporated in the executable. cpgit itself is MIT licensed.\n\n']
    for package, notices in entries:
        license_name = package.get('license') or 'See accompanying license files'
        output.extend(['=' * 72 + '\n', package['name'] + ' ' + package['version'] + '\n',
                       'Declared license: ' + license_name + '\n'])
        if package.get('repository'):
            output.append('Repository: ' + package['repository'] + '\n')
        if package.get('authors'):
            output.append('Authors: ' + ', '.join(package['authors']) + '\n')
        if not notices:
            # Some crates omit workspace license files from their published
            # archive. Choose their explicit Apache-2.0 option, preserving the
            # available package attribution and the full standard license.
            if 'Apache-2.0' not in license_name or not apache:
                raise RuntimeError('Missing dependency license: ' + package['name'])
            output.append('Distribution license selected: Apache-2.0\n')
            notices = [('Apache License 2.0 (standard text)', apache)]
        for name, text in notices:
            output.extend(['\n--- ' + name + ' ---\n', text, '\n'])
        output.append('\n')
    output.extend(['\nZjax 3.1.2 (vendored browser asset)\n',
                   'Source: https://github.com/codepilotsf/zjax\n',
                   (Path(__file__).resolve().parents[1] / 'web/vendor/zjax.LICENSE').read_text(), '\n'])
    Path(sys.argv[1]).write_text(''.join(output), encoding='utf-8')
    print('Collected dependency notices for ' + str(len(packages)) + ' packages.')


if __name__ == '__main__':
    main()
