"""Passing reports and log lines on to another program as they come in (settings.json `forward_reports`, `forward_logs`).

For moving machine health somewhere else a step at a time: the other program builds its own pages from the same reports
while this add-on keeps alerting, so the two can be compared before anything changes on the devices. Both are best
effort: a copy that can't be sent is dropped, and nothing here waits on the other program."""

import socket
import threading
import urllib.request

reports = ''      # a URL each report body is posted to, as received
logs = None       # (host, port): each kept log line goes there over UDP as "<sender ip> <line>"
_sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
_said = set()


def configure(report_url, log_addr, note=None):
    """From settings.json: forward_reports ("http://host:port/report") and forward_logs ("host:port"); empty = off."""
    global reports, logs
    reports = report_url.strip() if isinstance(report_url, str) and report_url.strip().startswith(('http://', 'https://')) else ''
    logs = None
    if isinstance(log_addr, str) and ':' in log_addr:
        host, _, port = log_addr.strip().rpartition(':')
        if host and port.isdigit():
            logs = (host, int(port))
    if note and (reports or logs):
        note(f"settings.json: passing on {' and '.join(x for x, on in (('reports', reports), ('log lines', logs)) if on)}")


def _post(url, body, note):
    try:
        req = urllib.request.Request(url, data=body, headers={'Content-Type': 'application/json'}, method='POST')
        with urllib.request.urlopen(req, timeout=10) as r:
            r.read()
        _said.discard('report')
    except Exception as e:  # best effort; say it once until it works again
        if note and 'report' not in _said:
            note(f"passing a report on failed: {e}")
        _said.add('report')


def report(body, note=None):
    """Posts one report body (bytes) to forward_reports in the background."""
    if reports and body:
        threading.Thread(target=_post, args=(reports, body, note), daemon=True).start()


def log_line(ip, text):
    """Sends one kept log line to forward_logs."""
    if logs:
        try:
            _sock.sendto(f"{ip} {text}".encode('utf-8', 'replace')[:8000], logs)
        except OSError:
            pass
