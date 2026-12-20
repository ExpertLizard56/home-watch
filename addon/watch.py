"""Home watch: runs the house's service checks, gathers what other programs say is wrong, and sends the alerts.

It leaves every notice in Home Assistant's notifications and sends it to the phones (at most once a day per problem),
and serves the page (the Home Assistant sidebar, or the add-on's port 8790).

The parts: watch.py (this: alerts, the web door), services.py (the service checks), problems.py (the problems other
programs write down, and their machines' reports), parts.py (other apps' own part lists), page.html (the page).

GET /health answers the Supervisor's watchdog (config.yaml's `watchdog`): 200 "ok" while the service-check loop is
going round, 503 with a short reason when it has stopped, so Home Assistant restarts an add-on that hangs, not only one
that exits. It carries no data and no secret.

Borrowed, with credit:
- Uptime Kuma (MIT): the monitor types, their rules and the page's strip, uptime and outages.
"""

import json
import os
import signal
import sys
import threading
import time
import urllib.request
from datetime import datetime, timedelta
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

import parts
import problems
import services

DATA = services.DATA
STATE_FILE = f'{DATA}/state.json'
LOG_FILE = f'{DATA}/log.txt'
SETTINGS_FILE = f'{DATA}/settings.json'
# Home Assistant's API, through the Supervisor: every notice is left in its notifications and then sent to the notify
# services (needs homeassistant_api: true in config.yaml).
SUPERVISOR = 'http://supervisor'
# A rule shared with other add-ons: an ISO time with a zone in this file silences the phones until then.
QUIET_FILE = '/share/phone-quiet-until.txt'

OPTIONS_FILE = os.environ.get('HOME_WATCH_OPTIONS', '/data/options.json')
PAGE = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'page.html')
PORT = int(os.environ.get('HOME_WATCH_PORT', '8790'))
EVERY = 60          # seconds between looks at the problems
PARTS_EVERY = 300   # and at the other apps' part lists
# Address prefixes allowed to open the page: the private ranges and Home Assistant's ingress.
DEFAULT_NETWORKS = ('10.', '127.', '192.168.', *(f'172.{n}.' for n in range(16, 32)), '172.30.32.')

lock = threading.Lock()
state = {'sent': {}, 'problems': {}}  # {key: when its alert went out}, {key: [name, message]}
options = {}
networks = DEFAULT_NETWORKS  # address prefixes allowed to open the page, from settings.json (push calls skip it)
heal_script = services.HEAL_SCRIPT  # the Home Assistant script self-heal calls, {app} filled in per check
forward_reports = ''  # see pass_report()


def note(text):
    line = f"{datetime.now():%Y-%m-%d %H:%M} {text}"
    print(line, flush=True)
    with open(LOG_FILE, 'a', encoding='utf-8') as f:
        f.write(line + '\n')


def save_state():
    with lock:
        text = json.dumps(state)
    tmp = STATE_FILE + '.tmp'
    with open(tmp, 'w', encoding='utf-8') as f:
        f.write(text)
    os.replace(tmp, STATE_FILE)


# ---- the settings ------------------------------------------------------------------------------------------------

def load_settings(note=None):
    """The home's own names and numbers, from /share/home-watch/settings.json (an example is addon/settings.example.json).

    Every key is optional, a missing file is the normal first run, nothing in it is secret, and it is read at start:
    allowed_networks (who may open the page), problems and machines_url (what other programs found, problems.py),
    heal_script (the Home Assistant script self-heal calls, {app} filled in per check), heal_containers
    ({app: container}: outside Home Assistant, self-heal restarts that container through Docker instead) and
    part_health (other apps' part lists to watch, parts.py)."""
    global networks, heal_script, forward_reports
    got = {}
    try:
        with open(SETTINGS_FILE, encoding='utf-8') as f:
            got = json.load(f)
    except FileNotFoundError:
        pass
    except (OSError, ValueError) as e:
        if note:
            note(f"settings.json unreadable ({e}); using the defaults")
    if not isinstance(got, dict):
        got = {}
    asked = got.get('allowed_networks')
    networks = tuple(str(n).strip() for n in asked if str(n).strip()) if isinstance(asked, list) else ()
    if not networks:  # nothing said: the private ranges, so a typo can't lock the page out
        networks = DEFAULT_NETWORKS
    asked = got.get('heal_script')
    heal_script = services.HEAL_SCRIPT
    if isinstance(asked, str) and '{app}' in asked:
        heal_script = asked.strip()
    elif asked and note:  # a pattern with no {app} would call one script for every app: say so
        note(f"settings.json: heal_script has no {{app}} in it, so it is not used ({services.HEAL_SCRIPT})")
    asked = got.get('heal_containers')  # outside Home Assistant: {app: container} restarted through Docker
    services.heal_containers = {str(k).strip(): str(v).strip() for k, v in asked.items()
                                if str(k).strip() and str(v).strip()} if isinstance(asked, dict) else {}
    parts.configure(got.get('part_health'), note)  # other apps' own part lists (parts.py)
    problems.configure(got.get('problems'), got.get('machines_url'), note)
    asked = got.get('forward_reports')
    forward_reports = asked if isinstance(asked, str) and asked.startswith(('http://', 'https://')) else ''


# ---- notices -------------------------------------------------------------------------------------------------------

def supervisor_call(path, payload=None):
    """Call Home Assistant's API through the Supervisor, with the token it gives this add-on (homeassistant_api).

    A payload makes it a JSON POST; no payload is a GET."""
    body = json.dumps(payload).encode() if payload is not None else None
    req = urllib.request.Request(f'{SUPERVISOR}{path}', data=body, method='POST' if body else 'GET', headers={
        'Authorization': f"Bearer {os.environ.get('SUPERVISOR_TOKEN', '')}", 'Content-Type': 'application/json'})
    with urllib.request.urlopen(req, timeout=20) as r:
        return json.loads(r.read().decode('utf-8', 'replace') or 'null')


def quiet_until():
    """The time in QUIET_FILE while it is still in the future, else None (the phones are not quiet).

    A rule shared with other add-ons: an ISO time with a zone (2026-11-16T12:00:00-05:00) silences the phones
    until then. A missing file, text that is not a time, or a time with no zone all mean not quiet, because without a
    zone it cannot be compared with now safely."""
    try:
        with open(QUIET_FILE, encoding='utf-8') as f:
            until = datetime.fromisoformat(f.read().strip())
    except (OSError, ValueError):
        return None
    if until.tzinfo is None:
        return None
    return until if until > datetime.now().astimezone() else None


def phone_names():
    """The notify services a notice goes to: every one the companion app makes (they all start mobile_app_)."""
    for domain in supervisor_call('/core/api/services') or []:
        if isinstance(domain, dict) and domain.get('domain') == 'notify':
            return [name for name in (domain.get('services') or {}) if name.startswith('mobile_app_')]
    return []


def send(title, message):
    """One notice: into Home Assistant's notifications, then to the phones unless the house is quiet.

    Every notice is also
    left in Home Assistant's notifications, the durable record; then it goes to every phone (each mobile_app_ notify
    service); while QUIET_FILE holds a future time step 2 is skipped
    and that is logged; and a failure is logged, never raised. The persistent notification is what says the notice got
    through: a phone that cannot be reached does not make the add-on send the same alert again.

    Outside Home Assistant (no SUPERVISOR_TOKEN) there is nowhere to send it, so the notice only goes to the log and
    counts as sent, so the same alert is not tried again."""
    if not os.environ.get('SUPERVISOR_TOKEN'):
        note(f"notice: {title} - {message}")
        return True
    posted = False
    try:
        supervisor_call('/core/api/services/persistent_notification/create', {'title': title, 'message': message})
        posted = True
    except Exception as e:
        note(f"could not leave a notification: {title} - {message} ({e})")
    until = quiet_until()
    if until:
        note(f"phones quiet until {until.isoformat()}: {title} - {message}")
        return posted
    try:
        names = phone_names()
    except Exception as e:
        note(f"could not list the phones: {title} - {message} ({e})")
        return posted
    if not names:
        note(f"no phone to notify: {title} - {message}")
        return posted
    for name in names:
        try:
            supervisor_call(f'/core/api/services/notify/{name}', {'title': title, 'message': message, 'data': {}})
        except Exception as e:
            note(f"could not notify {name}: {title} - {message} ({e})")
    return posted


def check():
    """Alert once a day per problem. A problem that clears is forgotten, so it alerts again if it returns."""
    found, held = problems.read(note)
    for app, why, at in held:
        services.hold({app: why}, at)
    with lock:
        sent = dict(state['sent'])
    keep = {}
    for key, (title, msg) in found.items():
        when = sent.get(key)
        if not when or time.time() - when >= 86400:
            note(f"ALERT {key} - {msg}")
            if send(title, msg):
                when = time.time()
        if when:
            keep[key] = when
    now_open = {k: list(v) for k, v in found.items()}
    with lock:
        changed = (state['sent'], state['problems']) != (keep, now_open)
        state['sent'], state['problems'] = keep, now_open
    if changed:
        save_state()


def loop():
    last_parts = 0
    while True:
        started = time.time()
        try:
            check()
        except Exception as e:
            note(f"check failed: {e}")
        if started - last_parts >= PARTS_EVERY - 5:
            last_parts = started
            try:
                parts.check(send, note)
            except Exception as e:
                note(f"part health failed: {e}")
        time.sleep(max(10, EVERY - (time.time() - started)))


# ---- Home watch's own log, as the page downloads it ----------------------------------------------------------------

def stamp(line):
    """The time at the start of a log line (note writes it), or None."""
    try:
        return datetime.strptime(line[:16], '%Y-%m-%d %H:%M')
    except ValueError:
        return None


def own_log(days):
    """The log's lines of the last `days` calendar days (1 is today, 0 everything); a line with no time of its own goes
    with the one before it."""
    after = None
    if days:
        after = datetime.now().replace(hour=0, minute=0, second=0, microsecond=0) - timedelta(days=days - 1)
    out, seen = [], None
    try:
        with open(LOG_FILE, encoding='utf-8', errors='replace') as f:
            for line in f:
                seen = stamp(line) or seen
                if not after or (seen and seen >= after):
                    out.append(line)
    except OSError:
        pass
    return ''.join(out)


# ---- the web door ------------------------------------------------------------------------------------------------

TRUSTED_PROXIES = ('172.30.32.2', '127.0.0.1', '::1', '::ffff:127.0.0.1')


def ingress_request(headers, address):
    """Whether a login proxy sent this request for a signed-in user: Home Assistant's ingress (172.30.32.2) or a proxy
    on this same machine (127.0.0.1), which set X-Remote-User-Id and stripped any copy a client sent. Only such a
    request may change the checks. The header counts only from those addresses: with host networking
    any device could send it straight to the add-on's port, and those (and every other address) can view but not
    change."""
    return address in TRUSTED_PROXIES and bool(str(headers.get('X-Remote-User-Id') or '').strip())


def checks_payload(can_edit):
    """The Checks screen: the checks as the form edits them, the groups in use, the machines to pick from and whether
    this request may change anything."""
    body = services.checks_payload(can_edit)
    found = {machine: {'id': machine, 'name': m.get('label') or m.get('name') or machine, 'notes': sorted(m.get('notes') or {})}
             for machine, m in problems.machines(note).items()}
    for row in body['checks']:
        machine = row.get('machine')
        if machine and machine not in found:
            found[machine] = {'id': machine, 'name': machine}
    body['machines'] = list(found.values())
    return body


def pass_report(body):
    """For devices still posting machine reports here, which Home watch no longer reads: hand them to the program that
    does (settings.json's forward_reports). Goes away when nothing posts here any more."""
    req = urllib.request.Request(forward_reports, data=body, headers={'Content-Type': 'application/json'})
    with urllib.request.urlopen(req, timeout=10) as r:
        r.read()


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, code, body, kind='application/json', extra=None):
        data = body if isinstance(body, bytes) else (body if isinstance(body, str) else json.dumps(body)).encode()
        self.send_response(code)
        self.send_header('Content-Type', kind)
        self.send_header('Content-Length', str(len(data)))
        self.send_header('Cache-Control', 'no-store')
        for key, value in (extra or {}).items():
            self.send_header(key, value)
        self.end_headers()
        self.wfile.write(data)

    def body(self):
        if 'chunked' not in self.headers.get('Transfer-Encoding', '').lower():
            return self.rfile.read(int(self.headers.get('Content-Length', 0)))
        data = b''  # OpenWrt's wget (uclient-fetch) sends the report in chunks
        while True:
            size = int(self.rfile.readline().split(b';')[0].strip() or b'0', 16)
            if not size:
                self.rfile.readline()
                return data
            data += self.rfile.read(size)
            self.rfile.readline()

    def do_POST(self):
        if not self.client_address[0].startswith(networks):
            return self.reply(403, {'error': 'no'})
        parts = urlparse(self.path).path.rstrip('/').split('/')
        last = parts[-1]
        if last == 'report' and forward_reports:
            try:
                pass_report(self.body())
            except Exception as e:
                note(f"passing on a report from {self.client_address[0]} failed: {e}")
                return self.reply(502, {'error': 'could not pass it on'})
            return self.reply(200, {'ok': True})
        if len(parts) >= 3 and parts[-3:-1] == ['api', 'checks']:
            # The Checks screen changes the add-on's own files. Only Home Assistant's ingress may: that is the signed-in
            # panel.
            if not ingress_request(self.headers, self.client_address[0]):
                return self.reply(403, {'error': 'Checks can only be changed from the Home Assistant panel.'})
            body = self.json_body()
            return None if body is None else self.check_change(last, body)
        return self.reply(404, {'error': 'no'})

    def json_body(self):
        """The POSTed JSON object, or None after answering why it cannot be used."""
        try:
            got = json.loads(self.body() or b'{}')
        except ValueError as e:
            self.reply(400, {'error': f'bad JSON: {e}'})
            return None
        if not isinstance(got, dict):
            self.reply(400, {'error': 'send a JSON object'})
            return None
        return got

    def check_change(self, action, body):
        """One change from the Checks screen: save (add or edit), remove, move up/down, or a new push code."""
        try:
            cid = int(str(body.get('id')).strip()) if str(body.get('id') or '').strip() else None
        except (TypeError, ValueError):
            cid = None
        if action == 'save':
            row, errors = services.save_check(body, note)
            if errors:
                return self.reply(400, {'error': 'Please fix the fields marked.', 'fields': errors})
            return self.reply(200, {'ok': True, 'check': row, **{k: row[k] for k in ('push', 'url', 'curl') if k in row}})
        if action == 'remove':
            if cid is None or not services.remove_check(cid, note):
                return self.reply(404, {'error': 'No such check.'})
            return self.reply(200, {'ok': True})
        if action == 'move':
            try:
                by = int(body.get('by', 0))
            except (TypeError, ValueError):
                by = 0
            if cid is None or by not in (-1, 1) or not services.move_check(cid, by, note):
                return self.reply(404, {'error': 'No such check.'})
            return self.reply(200, {'ok': True})
        if action == 'code':
            row = services.new_code(cid, note) if cid is not None else None
            if not row:
                return self.reply(404, {'error': 'No such push check.'})
            return self.reply(200, {'ok': True, 'check': row, **{k: row[k] for k in ('push', 'url', 'curl') if k in row}})
        return self.reply(404, {'error': 'no'})

    def do_GET(self):
        if urlparse(self.path).path.rstrip('/') == '/health':
            # The Supervisor's watchdog (config.yaml's `watchdog`) calls this every minute and restarts the add-on when
            # it stops answering or is not well; Home Assistant counts an answer under 300 as healthy and 503 as not.
            # It answers before the address gate: the answer holds nothing about the house, and a house that narrows
            # allowed_networks must not be able to turn a healthy add-on into a restart loop. (The Supervisor's own
            # address, 172.30.32.x, is in the default list in any case.) The answer is one word and a reason.
            ok, why = services.health()
            return self.reply(200 if ok else 503, 'ok' if ok else why, 'text/plain; charset=utf-8')
        url = urlparse(self.path)
        q = parse_qs(url.query)
        parts = url.path.rstrip('/').split('/')
        last = parts[-1]
        if len(parts) >= 2 and parts[-2] == 'push':  # Uptime Kuma's push URL shape, so a pusher only changes port and code
            # Also before the address gate: the code is the secret (128 bits, compared in constant time), as in Uptime
            # Kuma and Healthchecks, so a job can report from any address it has, such as another add-on on Home
            # Assistant's internal network (172.30.33.x). The answer says only whether the code was right.
            ok = services.take_push(last, q)
            return self.reply(200 if ok else 404, {'ok': ok})
        if not self.client_address[0].startswith(networks):
            return self.reply(403, {'error': 'no'})
        try:
            days = max(0, min(366, int(q.get('days', ['1'])[0])))  # 0 = everything, for the log
        except ValueError:
            days = 1
        if len(parts) >= 2 and parts[-2] == 'log' and last == 'download':
            name = f'home-watch-{datetime.now():%Y-%m-%d}.log'
            return self.reply(200, own_log(days), 'text/plain; charset=utf-8',
                              {'Content-Disposition': f'attachment; filename="{name}"'})
        if last == 'services':
            uptime, strips = services.summary()
            return self.reply(200, {'monitors': services.snapshot(), 'uptime': uptime, 'strips': strips})
        if last == 'checks':
            return self.reply(200, checks_payload(ingress_request(self.headers, self.client_address[0])))
        if last == 'check':
            return self.reply(200, services.points(q.get('id', [''])[0], max(1, days)))
        if last == 'outages':
            return self.reply(200, services.outages(max(1, days)))
        if last == 'status':
            with lock:
                body = {'now': time.time(), 'problems': state['problems']}
            return self.reply(200, body)
        with open(PAGE, 'rb') as f:
            self.reply(200, f.read(), 'text/html; charset=utf-8')


def stop(*_):
    """Home Assistant stops the add-on with SIGTERM (updates, restarts)."""
    note("stopped")
    sys.exit(0)


def main():
    os.makedirs(DATA, exist_ok=True)
    try:
        with open(OPTIONS_FILE, encoding='utf-8') as f:
            options.update(json.load(f))
    except OSError:
        pass
    try:
        with open(STATE_FILE, encoding='utf-8') as f:
            got = json.load(f)
        state.update({key: got[key] for key in state if isinstance(got.get(key), dict)})
    except (OSError, ValueError, AttributeError):
        pass
    load_settings(note)
    note("started")
    signal.signal(signal.SIGTERM, stop)
    services.machine = lambda machine: problems.machines(note).get(machine)
    services.heal_script = heal_script
    threading.Thread(target=loop, daemon=True).start()
    threading.Thread(target=services.loop, args=(options, note), daemon=True).start()
    ThreadingHTTPServer(('0.0.0.0', PORT), Handler).serve_forever()


if __name__ == '__main__':
    main()
