#!/usr/bin/env python3
"""Publish verified release assets to an SSH host serving static files with Caddy."""
import argparse
import base64
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import tarfile
import tempfile

ROOT = '/var/www/bot-updates'
REPOS = ('acumen', 'satori-qq', 'satori-wx')
# All paths come from the allowlisted repo, validated tag and fixed asset names below.
# Only switch latest once every file exists. Retrying the same release is idempotent.
INSTALL = '''
set -eu
umask 022
dir=$1
tag=$2
mkdir -p "$dir"
cd "$dir"
exec 9>.publish.lock
flock -x 9
tmp=$(mktemp -d .incoming.XXXXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
tar -xf - -C "$tmp"
(cd "$tmp" && sha256sum --check --strict SHA256SUMS)
if [ -e "$tag" ]; then
    cmp "$tmp/SHA256SUMS" "$tag/SHA256SUMS"
    (cd "$tag" && sha256sum --check --strict SHA256SUMS)
else
    chmod 755 "$tmp"
    mv -T "$tmp" "$tag"
    tmp=$(mktemp -d .incoming.XXXXXXXX)
fi
if [ -L latest ]; then
    newer=$(printf '%s\\n%s\\n' "$(readlink latest)" "$tag" | sort -V | tail -n 1)
    [ "$newer" = "$tag" ] || { echo 'Refusing to move latest backwards' >&2; exit 1; }
fi
ln -s "$tag" "$tmp/latest"
mv -Tf "$tmp/latest" latest
'''


def manifest_files(repo, folder, tag):
    manifest = (folder / 'update.json').read_bytes()
    info = json.loads(manifest)
    version = info['version']
    if repo == 'acumen':
        if tag != 'v' + version:
            raise ValueError('inconsistent release version')
        names = ['acumen-termux-aarch64.gz', 'install.sh']
    else:
        expected = version if repo == 'satori-wx' else f"{info['versionCode']}-{version}"
        if tag != expected or tag != info['tag']:
            raise ValueError('inconsistent module tag')
        name = 'SatoriQQ-module.zip' if repo == 'satori-qq' else f'satori-wx-server-{tag}.zip'
        if info['zipUrl'] != f'https://github.com/araea/{repo}/releases/download/{tag}/{name}':
            raise ValueError('unexpected module URL')
        if hashlib.sha256((folder / name).read_bytes()).hexdigest() != info['sha256']:
            raise ValueError('module checksum mismatch')
        names = [name, 'CHANGELOG.md']
    return {name: (folder / name).read_bytes() for name in names} | {'update.json': manifest}


def verify_published(repo, tag, files):
    metadata = json.loads(subprocess.check_output([
        'gh', 'release', 'view', tag, '--repo', f'araea/{repo}',
        '--json', 'assets,isDraft,isPrerelease,tagName',
    ]))
    if metadata['tagName'] != tag or metadata['isDraft'] or metadata['isPrerelease']:
        raise ValueError('not a published stable release')
    digests = {a['name']: a.get('digest') for a in metadata['assets']}
    for name, data in files.items():
        if digests.get(name) != 'sha256:' + hashlib.sha256(data).hexdigest():
            raise ValueError(f'GitHub asset mismatch: {name}')


def envelope(manifest):
    key = Path(os.environ.get('SATORI_UPDATE_KEY', '~/.config/acumen/satori-update-rsa.pem')).expanduser()
    signature = subprocess.check_output(['openssl', 'dgst', '-sha256', '-sign', str(key)], input=manifest)
    return json.dumps({'payload': base64.b64encode(manifest).decode(),
                       'signature': base64.b64encode(signature).decode()}).encode()


def upload(host, repo, tag, files):
    checksums = ''.join(f'{hashlib.sha256(data).hexdigest()}  {name}\n' for name, data in files.items())
    with tempfile.TemporaryFile() as stream:
        with tarfile.open(mode='w', fileobj=stream) as tar:
            for name, data in (files | {'SHA256SUMS': checksums.encode()}).items():
                meta = tarfile.TarInfo(name)
                meta.size = len(data)
                meta.mode = 0o644
                tar.addfile(meta, io.BytesIO(data))
        stream.seek(0)
        cmd = shlex.join(['sh', '-c', INSTALL, 'publish', f'{ROOT}/{repo}', tag])
        subprocess.run(['ssh', '-oBatchMode=yes', '-oConnectTimeout=10', '--', host, cmd], stdin=stream, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('host')
    parser.add_argument('repo', choices=REPOS)
    parser.add_argument('tag')
    parser.add_argument('folder', type=Path)
    args = parser.parse_args()
    if not re.fullmatch(r'(?:v|[0-9]+-)[0-9]+\.[0-9]+\.[0-9]+', args.tag):
        parser.error('unexpected tag')
    files = manifest_files(args.repo, args.folder, args.tag)
    verify_published(args.repo, args.tag, files)
    if args.repo != 'acumen':
        files['signed.json'] = envelope(files['update.json'])
    upload(args.host, args.repo, args.tag, files)
    print(f'Published {args.repo} {args.tag} on {args.host}')


if __name__ == '__main__':
    main()
