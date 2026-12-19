"""forward.py: reports and log lines passed on to another program."""

import json
import socket
import threading
import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer

import forward


class Forward(unittest.TestCase):
    def tearDown(self):
        forward.configure('', '')

    def test_settings_that_make_no_sense_turn_it_off(self):
        forward.configure('ftp://x/report', 'no-port')
        self.assertEqual((forward.reports, forward.logs), ('', None))
        forward.configure(' http://127.0.0.1:1/report ', '127.0.0.1:5515')
        self.assertEqual((forward.reports, forward.logs), ('http://127.0.0.1:1/report', ('127.0.0.1', 5515)))

    def test_a_log_line_goes_out_with_its_sender(self):
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        sock.bind(('127.0.0.1', 0))
        sock.settimeout(2)
        forward.configure('', f"127.0.0.1:{sock.getsockname()[1]}")
        forward.log_line('10.0.0.1', 'kernel: hello')
        self.assertEqual(sock.recvfrom(100)[0], b'10.0.0.1 kernel: hello')
        sock.close()

    def test_a_report_is_posted_as_it_came(self):
        got, done = [], threading.Event()

        class Take(BaseHTTPRequestHandler):
            def do_POST(self):
                got.append(self.rfile.read(int(self.headers['Content-Length'])))
                self.send_response(200)
                self.end_headers()
                done.set()

            def log_message(self, *a):
                pass

        server = HTTPServer(('127.0.0.1', 0), Take)
        threading.Thread(target=server.handle_request, daemon=True).start()
        forward.configure(f"http://127.0.0.1:{server.server_port}/report", '')
        body = json.dumps({'machine': 'pc'}).encode()
        forward.report(body)
        self.assertTrue(done.wait(5))
        self.assertEqual(got, [body])
        server.server_close()

    def test_nothing_set_sends_nothing(self):
        forward.report(b'{}')
        forward.log_line('1.2.3.4', 'x')


if __name__ == '__main__':
    unittest.main()
