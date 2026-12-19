"""Which programs wrote to a Windows PC's drives, and what the hub makes of it.

The PC reporter sends `writers`, [[program, MB], ...]: the programs that wrote the most since its last report (each
process's bytes written against the reporter's own snapshot). The hub adds them up per program per hour - the open
hour in state.json, each finished hour as rows in /share/home-watch/writers/<machine> <year-month>.csv (time, program,
mb; kept 12 months, trail.py's tidy and drop) - and once an hour (watch.writes_jumps) works out from them:

- the last 24 h's top programs, shown on the machine's page;
- for a day of writes far over the usual (history.writes_jump): the top 3 ("Seen: ..."), how much no program it saw
  accounts for (programs that start and end between reports, such as builds) and a likely cause. A download (what came in
  over the network is at least DOWNLOAD_SHARE of what was written) or installs and updates (INSTALLERS wrote at least
  INSTALL_SHARE of it) are expected, so they are shown on the page only; anything else stays a phone alert;
- a runaway program: over RUNAWAY_GB and over RUNAWAY_TIMES its own usual day in each of the last two 24 h (the usual
  is the median of its whole days in the 7 before, the way history.writes_jump works). Installers are left out.
"""

import csv
import fnmatch
import glob
import os
import statistics
from datetime import datetime

import history
import trail

# Installer and updater programs, matched case-insensitively without .exe: their heavy days are expected.
INSTALLERS = ('msiexec', 'trustedinstaller', 'tiworker', 'wuauclt', 'mousocoreworker', 'usoclient', 'dism', 'dismhost',
              'winget', 'appinstallercli', 'windowspackagemanagerserver',
              'setup*', '*setup', 'install*', '*installer*', '*updater*')
DOWNLOAD_SHARE = 0.6  # net_rx at least this share of the day's writes = mostly a download
INSTALL_SHARE = 0.5   # installers wrote at least this share of the day's writes = mostly installs and updates
UNSEEN_SHARE = 0.1    # writes no seen program accounts for (it started and ended between reports): named past this
RUNAWAY_GB = 10       # a program's day over this and RUNAWAY_TIMES its usual, two 24 h running, is a runaway
RUNAWAY_TIMES = 3
WHOLE = 200           # reports in a 24 h window (of 288) for it to count as a whole day, as in history.writes_jump


def is_installer(name):
    name = str(name).lower()
    name = name.removesuffix('.exe')
    return any(fnmatch.fnmatchcase(name, pattern) for pattern in INSTALLERS)


def clean(raw):
    """[[program, MB], ...] from a report -> the same, checked, one entry per program, most first (at most 50)."""
    out = {}
    for item in raw or []:
        try:
            name, mb = str(item[0]).strip()[:60], float(item[1])
        except (TypeError, ValueError, IndexError):
            continue
        if name.lower().endswith('.exe'):
            name = name[:-4]
        if name and mb > 0:
            out[name] = out.get(name, 0) + mb
    return sorted(([k, round(v, 1)] for k, v in out.items()), key=lambda p: -p[1])[:50]


def hour_of(now):
    return int(now // 3600 * 3600)


def add(buf, now, writers):
    """Adds a report's writers to the open hour `buf` ({'hour': start, 'mb': {program: MB}}, kept in state.json).

    Returns the hour it closed, (start, {program: MB}), for write(), or None."""
    hour, done = hour_of(now), None
    if buf.get('hour') != hour:
        if buf.get('mb'):
            done = (buf['hour'], buf['mb'])
        buf.clear()
        buf.update(hour=hour, mb={})
    for name, mb in writers:
        buf['mb'][name] = round(buf['mb'].get(name, 0) + mb, 1)
    return done


def write(machine, hour, totals):
    os.makedirs(trail.WRITERS, exist_ok=True)
    path = f"{trail.WRITERS}/{machine} {datetime.fromtimestamp(hour):%Y-%m}.csv"
    new = not os.path.exists(path)
    stamp = f'{datetime.fromtimestamp(hour):%Y-%m-%d %H:%M}'
    with open(path, 'a', newline='', encoding='utf-8') as f:
        w = csv.writer(f)
        if new:
            w.writerow(['time', 'program', 'mb'])
        for name, mb in sorted(totals.items(), key=lambda p: -p[1]):
            w.writerow([stamp, name, mb])


def rows(machine, days, now, buf=None):
    """(hour start, program, MB) for the last `days`, the open hour `buf` included."""
    since = now - days * 86400
    out = []
    for path in sorted(glob.glob(f"{trail.WRITERS}/{glob.escape(machine)} *.csv"))[-(days // 28 + 2):]:
        with open(path, encoding='utf-8') as f:
            for r in csv.DictReader(f):
                try:
                    t = datetime.strptime(r['time'], '%Y-%m-%d %H:%M').timestamp()
                    mb = float(r['mb'])
                except (KeyError, TypeError, ValueError):
                    continue
                if t >= since:
                    out.append((t, r.get('program') or '', mb))
    if buf and buf.get('hour', 0) >= since:
        out += [(buf['hour'], name, mb) for name, mb in (buf.get('mb') or {}).items()]
    return out


def size(mb):
    gb = mb / 1000
    return f'{gb:.0f} GB' if gb >= 10 else f'{gb:.1f} GB' if gb >= 0.1 else f'{mb:.0f} MB'


def look(machine, now, buf=None, jump=None):
    """Everything the hub says from the writers, worked out once an hour:

    {'top': [[program, MB], ...] the last 24 h's ten biggest,
     'writes': (message, page_only) when `jump` (history.writes_jump's (gb, times)) says the day was far over the usual,
     'runaways': {program: message}}."""
    days = [{} for _ in range(9)]
    for t, name, mb in rows(machine, 10, now, buf):
        i = max(0, int((now - t - 3600) // 86400))  # by when the hour ended: an hour that ended 0-24 h ago is day 0
        if i < 9:
            days[i][name] = days[i].get(name, 0) + mb
    counts, written, came_in = [0] * 9, 0.0, 0.0
    for t, r in history.read(machine, 10):
        i = int((now - t) // 86400)
        if 0 <= i < 9:
            counts[i] += 1
            if i == 0:
                written += history.num(r.get('disk_write_mb')) or 0
                came_in += history.num(r.get('net_rx_mb')) or 0
    whole = [n >= WHOLE and bool(d) for n, d in zip(counts, days, strict=True)]
    top = sorted(([k, round(v, 1)] for k, v in days[0].items()), key=lambda p: -p[1])[:10]
    out = {'top': top, 'writes': None, 'runaways': {}}

    if jump:
        gb, times = jump
        total = max(written, gb * 1000)
        head = f"Wrote {gb:.0f} GB to its drives in the last day, about {times:.0f}x the usual"
        most = ', '.join(f'{name} {size(mb)}' for name, mb in top[:3])
        most = f' Seen: {most}.' if most else ''
        unseen = total - sum(days[0].values())
        if unseen >= max(1000, UNSEEN_SHARE * total):
            most += f" {size(unseen)} from programs it couldn't see (short ones, like builds and installers)."
        installs = sum(mb for name, mb in days[0].items() if is_installer(name))
        if came_in >= DOWNLOAD_SHARE * total:
            out['writes'] = (f"{head}, mostly a download ({came_in / 1000:.0f} GB came in).{most}", True)
        elif installs >= INSTALL_SHARE * total:
            out['writes'] = (f"{head}, mostly installs and updates.{most}", True)
        else:
            out['writes'] = (f"{head}.{most}", False)

    usual_days = [days[i] for i in range(2, 9) if whole[i]]
    before = [days[i] for i in range(2, 9)]
    for name in days[0]:
        if is_installer(name):
            continue
        a, b = days[0].get(name, 0) / 1000, days[1].get(name, 0) / 1000
        if a <= RUNAWAY_GB or b <= RUNAWAY_GB:
            continue
        if len(usual_days) >= 3:
            usual = statistics.median(d.get(name, 0) for d in usual_days) / 1000
        elif any(before) and not any(name in d for d in before):
            usual = 0.0  # new: the PC sent writers before, and this program never showed up in them
        else:
            continue  # too little history to say what its usual is
        if a > RUNAWAY_TIMES * usual and b > RUNAWAY_TIMES * usual:
            how = f"about {min(a, b) / usual:.0f}x its usual" if usual >= 0.001 else "and it is new here"
            out['runaways'][name] = (f"{name} has written about {(a + b) / 2:.0f} GB a day for 2 days, {how}. "
                                     "If it keeps on, check or roll back what changed.")
    return out
