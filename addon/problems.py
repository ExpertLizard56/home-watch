"""What other programs say is wrong, and their machines' latest reports.

Home watch doesn't look inside machines or apps itself. A program that does (a health collector, a radio hub) writes
what it finds as lines, and Home watch reads them, shows what's open and sends the alerts.

settings.json's `problems` names a folder. Each program has its own file in it, <program>.jsonl, one JSON object a line,
a line for every change:

    {"t": 1797730530, "part": "health", "key": "nas-hot", "state": "problem", "name": "NAS", "msg": "Running hot: 88 C"}

- state "problem": open from now on, or open with a new message; "cleared": over. The last line of a key is what
  counts, so either side can restart and nothing is lost. A program may rewrite its file with only what's open.
- state "hold": self-heal leaves the app in `key` alone, `msg` says why (its USB stick is unplugged, say). It is void
  15 minutes after `t`, so the program says it again while it lasts.

settings.json's `machines_url` is a page that answers {"machines": {id: {"name", "label", "last", "problems", "notes"}}}:
the machines the "machine" and "note" checks look at. `last` is the time of a machine's latest report. When the page
can't be read the last answer stays, and its times grow old by themselves, so those checks go down like for any machine
that stopped reporting.
"""

import glob
import json
import os
import threading
import time
import urllib.request

KEEP_FOR = 60  # seconds one answer of machines_url is used for
TIMEOUT = 10

folder = ''  # both from settings.json, see configure()
machines_url = ''
_lock = threading.Lock()
_files = {}  # path -> (its mtime and size, {key: (name, msg)}, [(app, why, t)])
_machines = {}
_asked = 0
_said = set()


def configure(asked_folder, asked_url, note=None):
    global folder, machines_url
    folder = asked_folder.strip() if isinstance(asked_folder, str) else ''
    machines_url = asked_url.strip() if isinstance(asked_url, str) else ''
    if machines_url and not machines_url.startswith(('http://', 'https://')):
        if note:
            note("settings.json: machines_url is not a web address, so it is not used")
        machines_url = ''


def _say_once(key, text, note):
    if note and key not in _said:
        note(text)
    _said.add(key)


def _read(path):
    """({key: (name, msg)} still open, [(app, why, t)] held) after one file's last line."""
    found, held = {}, {}
    with open(path, encoding='utf-8', errors='replace') as f:
        for line in f:
            try:
                got = json.loads(line)
                key, what = str(got['key']), got['state']
                if what == 'problem':
                    found[key] = (str(got.get('name') or key), str(got.get('msg') or ''))
                elif what == 'cleared':
                    found.pop(key, None)
                elif what == 'hold':
                    held[key] = (key, str(got.get('msg') or ''), float(got['t']))
            except (ValueError, KeyError, TypeError):
                continue  # a line half written, or not one of these
    return found, list(held.values())


def read(note=None):
    """({key: (name, msg)}, [(app, why, t)]) of every program's file; a file is only read again when it changed."""
    found, held = {}, []
    paths = sorted(glob.glob(os.path.join(glob.escape(folder), '*.jsonl'))) if folder else []
    for path in paths:
        try:
            at = os.stat(path)
            stamp = (at.st_mtime_ns, at.st_size)
            if path not in _files or _files[path][0] != stamp:
                _files[path] = (stamp, *_read(path))
            _said.discard(path)
        except OSError as e:
            _say_once(path, f"could not read {os.path.basename(path)}: {e}", note)
        if path in _files:
            found.update(_files[path][1])
            held += _files[path][2]
    for path in set(_files) - set(paths):
        del _files[path]
    return found, held


def machines(note=None):
    """{id: its latest report}, asked for at most once a minute."""
    global _machines, _asked
    with _lock:
        if machines_url and time.time() - _asked > KEEP_FOR:
            _asked = time.time()
            try:
                with urllib.request.urlopen(machines_url, timeout=TIMEOUT) as r:
                    got = json.load(r)['machines']
                _machines = {str(k): v for k, v in got.items() if isinstance(v, dict)}
                _said.discard('machines')
            except Exception as e:
                _say_once('machines', f"could not read the machines: {e}", note)
        return _machines
