#!/usr/bin/env python3
"""The Widevine CDM through Google's component update service, for
`tools/cef/fetch-widevine.sh': the request, the answer, and the CRX3.

  widevine.py request PRODVERSION   print the update check's JSON body
  widevine.py parse < RESPONSE      print the version, the package URL and
                                    its SHA-256, one per line
  widevine.py unpack CRX DIR [VERSION]
                                    write the CDM in CRX to DIR, a new
                                    directory, in Chromium's layout

Exit 0 on success, 1 when the answer or the package is not a usable
Linux x64 CDM, 2 on bad usage.
"""
import io
import json
import os
from pathlib import Path
import struct
import sys
import uuid
import zipfile

APP_ID = 'oimompecagnajdejgnnjijobebaeigek'
LIBRARY = '_platform_specific/linux_x64/libwidevinecdm.so'
# What is taken from the package; nothing else, so no member names a path
# outside DIR.
MEMBERS = ('manifest.json', 'LICENSE', 'LICENSE.txt', LIBRARY)
HOSTS = ('.google.com', '.googleapis.com', '.gvt1.com')


class Refused(Exception):
    """The answer or the package is not a usable Linux x64 CDM."""


def request(prodversion):
    """The update check asking for the Linux x64 CDM, as a dict."""
    return {'request': {
        'protocol': '3.1', '@updater': 'chromium', '@os': 'linux',
        'updaterversion': prodversion, 'prodversion': prodversion,
        'acceptformat': 'crx3', 'arch': 'x64', 'nacl_arch': 'x86-64',
        'os': {'platform': 'Linux', 'arch': 'x86_64'}, 'dedup': 'cr', 'ismachine': False,
        'requestid': f'{{{uuid.uuid4()}}}', 'sessionid': f'{{{uuid.uuid4()}}}',
        'app': [{'appid': APP_ID, 'version': '0.0.0.0', 'enabled': True,
                 'installsource': 'ondemand', 'updatecheck': {}}]}}


def trusted(url):
    """True when URL is HTTPS on one of Google's download hosts."""
    if not url.startswith('https://'):
        return False
    host = url[len('https://'):].split('/', 1)[0]
    return any(host.endswith(suffix) for suffix in HOSTS)


def parse(text):
    """The (version, URL, SHA-256) the update answer TEXT offers."""
    text = text.lstrip('﻿')
    if text.startswith(")]}'"):
        text = text[4:]
    apps = json.loads(text).get('response', {}).get('app', [])
    app = next((app for app in apps if app.get('appid') == APP_ID), None)
    check = (app or {}).get('updatecheck', {})
    if check.get('status') != 'ok':
        raise Refused(f'the update service offers no CDM (status {check.get("status")!r})')
    manifest = check.get('manifest', {})
    package = (manifest.get('packages', {}).get('package') or [{}])[0]
    digest, name, version = package.get('hash_sha256', ''), package.get('name', ''), manifest.get('version', '')
    urls = [url['codebase'] + name for url in check.get('urls', {}).get('url', []) if trusted(url.get('codebase', ''))]
    if len(digest) != 64 or not name or '/' in name or not version or not urls:
        raise Refused('the update answer names no HTTPS package from Google with a SHA-256')
    return version, urls[0], digest


def archive(data):
    """The zip inside the CRX3 bytes DATA."""
    if data[:4] != b'Cr24' or len(data) < 12:
        raise Refused('not a CRX package')
    version, header = struct.unpack_from('<II', data, 4)
    if version != 3:
        raise Refused(f'CRX version {version}, not 3')
    body = data[12 + header:]
    if body[:2] != b'PK':
        raise Refused('the CRX holds no zip')
    return zipfile.ZipFile(io.BytesIO(body))


def check_library(data):
    """Refuse DATA unless it is a 64-bit x86-64 ELF shared object."""
    if data[:4] != b'\x7fELF' or data[4] != 2 or struct.unpack_from('<HH', data, 16) != (3, 62):
        raise Refused('the package\'s libwidevinecdm.so is no x86-64 shared object')


def unpack(crx, dest, version=None):
    """Write the CDM in the CRX3 file CRX to DEST, which must not exist."""
    zipped = archive(Path(crx).read_bytes())
    names = set(zipped.namelist())
    if 'manifest.json' not in names or LIBRARY not in names:
        raise Refused('the package lacks manifest.json or ' + LIBRARY)
    manifest = json.loads(zipped.read('manifest.json'))
    if version and manifest.get('version') != version:
        raise Refused(f'the manifest says {manifest.get("version")!r}, the update service {version!r}')
    check_library(zipped.read(LIBRARY))
    dest = Path(dest)
    dest.mkdir()
    for name in MEMBERS:
        if name in names:
            path = dest / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(zipped.read(name))
    (dest / LIBRARY).chmod(0o755)


def main(argv):
    try:
        if argv[:1] == ['request'] and len(argv) == 2:
            print(json.dumps(request(argv[1])))
        elif argv == ['parse']:
            print('\n'.join(parse(sys.stdin.read())))
        elif argv[:1] == ['unpack'] and len(argv) in (3, 4):
            unpack(*argv[1:])
        else:
            print(__doc__.strip(), file=sys.stderr)
            return 2
    except (Refused, ValueError, KeyError, OSError, zipfile.BadZipFile) as error:
        print(f'widevine: {error}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
