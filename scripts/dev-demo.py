#!/usr/bin/env python3
"""Disposable local evaluation launcher for cpgit (development mode only).

Starts a temporary cpgit daemon, browser console, loopback SMTP sink (printing
sign-in codes to your terminal), and an optional rootless loopback OpenSSH
listener. Never touches system accounts, host SSH configuration, or production
paths. Never expose this development launcher to a network.
"""
import argparse
import getpass
import http.client
from http.cookies import SimpleCookie
from html.parser import HTMLParser
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import signal
import socket
import socketserver
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse

ROOT = Path(__file__).resolve().parents[1]
EXTRA_BIN_DIRS = ('/usr/sbin', '/sbin', '/usr/local/sbin', '/usr/bin', '/bin')


def find_cmd(name):
    parts = [p for p in os.environ.get('PATH', '').split(os.pathsep) if p]
    for extra in EXTRA_BIN_DIRS:
        if extra not in parts:
            parts.append(extra)
    return shutil.which(name, path=os.pathsep.join(parts))


def resolve_binary(explicit):
    if explicit:
        path = explicit.resolve()
        if not path.is_file():
            raise RuntimeError(f'Binary not found: {path}')
        return path
    candidates = [ROOT / 'target/release/gitsvc', ROOT / 'target/debug/gitsvc']
    existing = [p for p in candidates if p.is_file()]
    if not existing:
        raise RuntimeError(
            'gitsvc binary not found. Build it first with:\n'
            '  cargo build --release --locked   (or: cargo build --locked)'
        )
    # Prefer the most recently built binary so local edits are picked up.
    return max(existing, key=lambda p: p.stat().st_mtime)


def pick_port(requested, label):
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    try:
        sock.bind(('127.0.0.1', requested))
        return sock.getsockname()[1]
    except OSError as exc:
        raise RuntimeError(
            f'Loopback {label} port {requested} is unavailable ({exc.strerror or exc}). '
            f'Pass --{label}-port PORT (or 0 for an automatic port).'
        ) from exc
    finally:
        sock.close()


class LocalSmtpSink(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True

    def __init__(self, quiet=False):
        self.codes = {}
        self.lock = threading.Lock()
        self.quiet = quiet

        class Handler(socketserver.StreamRequestHandler):
            def handle(self):
                self.connection.settimeout(10)

                def reply(text):
                    self.wfile.write(text.encode() + b'\r\n')
                    self.wfile.flush()

                reply('220 127.0.0.1 cpgit-local-demo')
                recipient = ''
                while line := self.rfile.readline():
                    text = line.decode(errors='replace').strip()
                    upper = text.upper()
                    if upper.startswith(('EHLO', 'HELO')):
                        reply('250 127.0.0.1')
                    elif upper.startswith('RCPT TO:'):
                        recipient = text.split(':', 1)[1].strip().strip('<>')
                        reply('250 OK')
                    elif upper == 'DATA':
                        reply('354 Send data')
                        chunks = []
                        while chunk := self.rfile.readline():
                            if chunk in (b'.\r\n', b'.\n'):
                                break
                            chunks.append(chunk)
                        body = b''.join(chunks).decode(errors='replace')
                        match = re.search(r'code is (\d{8})', body)
                        if match:
                            code = match.group(1)
                            with self.server.lock:
                                self.server.codes[recipient] = code
                            if not self.server.quiet:
                                print(
                                    '\n'
                                    + '=' * 60
                                    + f'\ncpgit demo sign-in code for {recipient}: {code}\n'
                                    + '=' * 60,
                                    flush=True,
                                )
                        reply('250 queued')
                    elif upper == 'QUIT':
                        reply('221 Bye')
                        break
                    else:
                        reply('250 OK')

        super().__init__(('127.0.0.1', 0), Handler)
        threading.Thread(target=self.serve_forever, daemon=True).start()

    def wait_for_code(self, email, timeout=10.0):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            with self.lock:
                code = self.codes.get(email)
            if code:
                return code
            time.sleep(0.05)
        raise RuntimeError(f'Timed out waiting for local sign-in code for {email}.')


class _FormParser(HTMLParser):
    def __init__(self, html):
        super().__init__()
        self.forms = []
        self._current = None
        self.feed(html)

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == 'form':
            self._current = {'action': attrs.get('action', ''), 'fields': {}}
            self.forms.append(self._current)
        elif self._current is not None and tag == 'input' and attrs.get('name'):
            self._current['fields'][attrs['name']] = attrs.get('value', '')

    def handle_endtag(self, tag):
        if tag == 'form':
            self._current = None

    def find(self, action):
        return next(f for f in self.forms if f['action'] == action)


def run_smoke_test(http_port, email, smtp):
    origin = f'http://127.0.0.1:{http_port}'
    cookies = {}

    def req(method, path, form=None):
        headers = {}
        if cookies:
            headers['Cookie'] = '; '.join(f'{k}={v}' for k, v in cookies.items())
        body = None
        if method == 'POST':
            headers['Origin'] = origin
        if form is not None:
            headers['Content-Type'] = 'application/x-www-form-urlencoded'
            body = urllib.parse.urlencode(form)
        conn = http.client.HTTPConnection('127.0.0.1', http_port, timeout=10)
        conn.request(method, path, body, headers)
        res = conn.getresponse()
        data = res.read().decode(errors='replace')
        for key, value in res.getheaders():
            if key.lower() == 'set-cookie':
                jar = SimpleCookie()
                jar.load(value)
                for name, morsel in jar.items():
                    if morsel['max-age'] == '0':
                        cookies.pop(name, None)
                    else:
                        cookies[name] = morsel.value
        status = res.status
        conn.close()
        return status, data

    status, login_html = req('GET', '/login')
    if status != 200 or 'Sign in to cpgit' not in login_html:
        raise RuntimeError(f'Unexpected /login response: {status}')
    form = _FormParser(login_html).find('/login')
    status, _ = req('POST', '/login', {**form['fields'], 'email': email})
    if status != 303:
        raise RuntimeError(f'Unexpected POST /login status: {status}')
    code = smtp.wait_for_code(email)
    status, verify_html = req('GET', '/login')
    if status != 200:
        raise RuntimeError(f'Unexpected challenge /login response: {status}')
    verify_form = _FormParser(verify_html).find('/login/verify')
    status, _ = req('POST', '/login/verify', {**verify_form['fields'], 'code': code})
    if status != 303:
        raise RuntimeError(f'Unexpected POST /login/verify status: {status}')
    status, repos_html = req('GET', '/repositories')
    if status != 200 or 'Repositories' not in repos_html:
        raise RuntimeError(f'Unexpected /repositories response after sign-in: {status}')


def start_demo(args):
    os.umask(0o077)
    if not sys.platform.startswith('linux'):
        raise RuntimeError('cpgit requires Linux.')
    git_path = find_cmd('git')
    if not git_path:
        raise RuntimeError('Missing prerequisite: git.')
    git_real = Path('/usr/bin/git') if Path('/usr/bin/git').is_file() else Path(git_path).resolve()
    binary = resolve_binary(args.binary)
    http_port = pick_port(args.http_port, 'http')

    sshd_path = None if args.no_ssh else find_cmd('sshd')
    ssh_keygen = None if args.no_ssh else find_cmd('ssh-keygen')
    ssh_enabled = bool(sshd_path and ssh_keygen)
    ssh_port = pick_port(args.ssh_port, 'ssh') if ssh_enabled else 2222

    temp_ctx = None
    if args.dir:
        root = args.dir.resolve()
        root.mkdir(parents=True, exist_ok=True)
    else:
        temp_ctx = tempfile.TemporaryDirectory(prefix='cpgit-demo-')
        root = Path(temp_ctx.name)

    smtp = LocalSmtpSink(quiet=args.smoke_test)
    daemon = None
    web = None
    sshd = None
    daemon_log = None
    web_log = None
    ssh_log = None

    try:
        mail_path = root / 'mail.toml'
        mail_path.write_text(
            f'server = "127.0.0.1"\n'
            f'port = {smtp.server_address[1]}\n'
            f'from = "cpgit@example.test"\n'
            f'tls = "development"\n',
            encoding='utf-8',
        )
        mail_path.chmod(0o600)

        uid = os.getuid()
        gid = os.getgid()
        cfg_path = root / 'config.toml'
        cfg_path.write_text(
            f'data_root = {json.dumps(str(root / "data"))}\n'
            f'runtime_root = {json.dumps(str(root / "run"))}\n'
            f'git = {json.dumps(str(git_real))}\n'
            f'executable = {json.dumps(str(binary))}\n'
            f'hooks = {json.dumps(str(root / "hooks"))}\n'
            f'daemon_uid = {uid}\n'
            f'git_uid = {uid}\n'
            f'lookup_uid = {uid}\n'
            f'git_gid = {gid}\n'
            f'lookup_gid = {gid}\n'
            f'web_uid = {uid}\n'
            f'web_gid = {gid}\n'
            f'web_mail_file = {json.dumps(str(mail_path))}\n'
            f'public_ssh_host = "127.0.0.1"\n'
            f'public_ssh_port = {ssh_port}\n'
            f'development = true\n'
            f'minimum_free_bytes = 0\n'
            f'minimum_free_percent = 0\n'
            f'minimum_free_inodes = 0\n',
            encoding='utf-8',
        )
        cfg_path.chmod(0o600)

        token_file = root / 'operator-token'
        if not (root / 'data/control/service.sqlite3').exists():
            init_proc = subprocess.run(
                [str(binary), '--config', str(cfg_path), 'init', '--admin-email', args.email],
                capture_output=True,
                text=True,
                timeout=30,
            )
            if init_proc.returncode != 0:
                raise RuntimeError(f'gitsvc init failed: {init_proc.stderr.strip()}')
            bootstrap = json.loads(init_proc.stdout)
            token_file.write_text(bootstrap['token'] + '\n', encoding='utf-8')
            token_file.chmod(0o600)
        if not (root / 'hooks').exists():
            hooks_proc = subprocess.run(
                [str(binary), '--config', str(cfg_path), 'install-hooks'],
                capture_output=True,
                text=True,
                timeout=30,
            )
            if hooks_proc.returncode != 0:
                raise RuntimeError(f'gitsvc install-hooks failed: {hooks_proc.stderr.strip()}')

        daemon_log = open(root / 'daemon.log', 'a+', encoding='utf-8')
        daemon = subprocess.Popen(
            [str(binary), '--config', str(cfg_path), 'serve'],
            stdout=daemon_log,
            stderr=daemon_log,
        )
        for _ in range(100):
            if daemon.poll() is not None:
                daemon_log.flush()
                raise RuntimeError(
                    'Daemon exited unexpectedly:\n' + (root / 'daemon.log').read_text(encoding='utf-8')
                )
            probe = subprocess.run(
                [str(binary), '--config', str(cfg_path), 'status', '--token-file', str(token_file)],
                capture_output=True,
                text=True,
                timeout=10,
            )
            if probe.returncode == 0:
                break
            time.sleep(0.05)
        else:
            raise RuntimeError('Timed out waiting for demo daemon readiness.')

        web_cfg = root / 'web.toml'
        web_cfg.write_text(
            f'listen = "127.0.0.1:{http_port}"\n'
            f'public_origin = "http://127.0.0.1:{http_port}"\n'
            f'socket = {json.dumps(str(root / "run/web.sock"))}\n'
            f'daemon_uid = {uid}\n'
            f'development = true\n'
            f'automatic_https = false\n',
            encoding='utf-8',
        )
        web_cfg.chmod(0o600)
        web_log = open(root / 'web.log', 'a+', encoding='utf-8')
        web = subprocess.Popen(
            [str(binary), 'web', '--web-config', str(web_cfg)],
            stdout=web_log,
            stderr=web_log,
        )
        for _ in range(100):
            if web.poll() is not None:
                web_log.flush()
                raise RuntimeError(
                    'Web process exited unexpectedly:\n' + (root / 'web.log').read_text(encoding='utf-8')
                )
            try:
                with socket.create_connection(('127.0.0.1', http_port), timeout=0.2):
                    break
            except OSError:
                time.sleep(0.05)
        else:
            raise RuntimeError('Timed out waiting for demo web console.')

        known_hosts = None
        if ssh_enabled:
            user = getpass.getuser()
            bindir = root / 'bin'
            bindir.mkdir(exist_ok=True)
            entry = bindir / 'gitsvc-session'
            entry.write_text(
                '#!/usr/bin/env python3\n'
                'import os, sys\n'
                f'os.execv({str(binary)!r}, [{str(binary)!r}, "--config", {str(cfg_path)!r}, '
                '"restricted-login", "-c", "gitsvc-session " + sys.argv[1]])\n',
                encoding='utf-8',
            )
            entry.chmod(0o700)
            hostkey = root / 'hostkey'
            if not hostkey.exists():
                subprocess.run(
                    [ssh_keygen, '-q', '-t', 'ed25519', '-N', '', '-f', str(hostkey)],
                    check=True,
                    capture_output=True,
                    text=True,
                    timeout=30,
                )
            known_hosts = root / 'known_hosts'
            pubkey = hostkey.with_suffix('.pub').read_text(encoding='utf-8').strip()
            known_hosts.write_text(f'[127.0.0.1]:{ssh_port} {pubkey}\n', encoding='utf-8')
            sshd_cfg = root / 'sshd_config'
            sshd_cfg.write_text(
                f'Port {ssh_port}\n'
                'ListenAddress 127.0.0.1\n'
                f'HostKey {hostkey}\n'
                f'PidFile {root}/sshd.pid\n'
                'AuthorizedKeysFile none\n'
                f'AuthorizedKeysCommand /usr/bin/env {binary} --config {cfg_path} authorized-key %t %k\n'
                f'AuthorizedKeysCommandUser {user}\n'
                'AuthenticationMethods publickey\n'
                'PubkeyAuthentication yes\n'
                'PubkeyAcceptedAlgorithms ssh-ed25519,rsa-sha2-512,rsa-sha2-256\n'
                'RequiredRSASize 3072\n'
                'PasswordAuthentication no\n'
                'KbdInteractiveAuthentication no\n'
                'UsePAM no\n'
                'StrictModes no\n'
                'PermitRootLogin no\n'
                'PermitTTY no\n'
                'AllowTcpForwarding no\n'
                'AllowStreamLocalForwarding no\n'
                'AllowAgentForwarding no\n'
                'X11Forwarding no\n'
                'PermitTunnel no\n'
                'PermitUserRC no\n'
                'PermitUserEnvironment no\n'
                'AcceptEnv GIT_PROTOCOL\n'
                f'SetEnv PATH={bindir}:/usr/bin:/bin\n'
                'LogLevel VERBOSE\n',
                encoding='utf-8',
            )
            test_sshd = subprocess.run(
                [sshd_path, '-t', '-f', str(sshd_cfg)],
                capture_output=True,
                text=True,
                timeout=15,
            )
            if test_sshd.returncode == 0:
                ssh_log = open(root / 'ssh.log', 'a+', encoding='utf-8')
                sshd = subprocess.Popen(
                    [sshd_path, '-D', '-e', '-f', str(sshd_cfg)],
                    stdout=ssh_log,
                    stderr=ssh_log,
                )
                for _ in range(100):
                    if sshd.poll() is not None:
                        ssh_enabled = False
                        sshd = None
                        break
                    try:
                        with socket.create_connection(('127.0.0.1', ssh_port), timeout=0.2):
                            break
                    except OSError:
                        time.sleep(0.05)
                else:
                    ssh_enabled = False
                    sshd.terminate()
                    sshd.wait(timeout=10)
                    sshd = None
            else:
                ssh_enabled = False

        if args.smoke_test:
            run_smoke_test(http_port, args.email, smtp)
            print('PASS: local demo web console and loopback sign-in flow')
            return 0

        user = getpass.getuser()
        print('cpgit local evaluation mode (loopback only – never use in production)')
        print(f'  Web console:  http://127.0.0.1:{http_port}')
        print(f'  Admin email:  {args.email}')
        print(f'  State dir:    {root}' + (' (kept on exit)' if args.dir else ' (temporary, deleted on exit)'))
        print('\nHow to try it:')
        print(f'  1. Open http://127.0.0.1:{http_port} in your browser.')
        print(f'  2. Sign in with "{args.email}" – the 8-digit code will print in this terminal.')
        print('  3. Add your SSH public key under "SSH keys" and create a repository.')
        if ssh_enabled and known_hosts is not None:
            ssh_cmd = shlex.join([
                'ssh',
                '-o',
                f'UserKnownHostsFile={known_hosts}',
                '-o',
                'StrictHostKeyChecking=yes',
            ])
            print(f'  4. Clone/push locally over SSH on port {ssh_port} (replace "git@" with "{user}@"):')
            print(f'     GIT_SSH_COMMAND={shlex.quote(ssh_cmd)} \\')
            print(f'       git clone ssh://{user}@127.0.0.1:{ssh_port}/<clone-name>.git')
        elif args.no_ssh:
            print('  4. Local SSH listener disabled (--no-ssh); web console only.')
        else:
            print('  4. OpenSSH server (sshd) not available; web console running without local SSH.')
        print('\nPress Ctrl+C to stop.\n', flush=True)

        stop = threading.Event()

        def handle_signal(_signum, _frame):
            stop.set()

        signal.signal(signal.SIGINT, handle_signal)
        signal.signal(signal.SIGTERM, handle_signal)
        while not stop.wait(0.5):
            if daemon.poll() is not None:
                raise RuntimeError('Demo daemon exited unexpectedly; see ' + str(root / 'daemon.log'))
            if web.poll() is not None:
                raise RuntimeError('Demo web process exited unexpectedly; see ' + str(root / 'web.log'))
        print('\nStopping cpgit local demo...')
        return 0
    finally:
        for proc in (sshd, web, daemon):
            if proc is not None and proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=5)
        smtp.shutdown()
        smtp.server_close()
        for handle in (ssh_log, web_log, daemon_log):
            if handle is not None:
                handle.close()
        if temp_ctx is not None:
            temp_ctx.cleanup()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, help='Path to compiled gitsvc binary.')
    parser.add_argument('--http-port', type=int, default=8080, help='Loopback HTTP port (default: 8080; 0 for automatic).')
    parser.add_argument('--ssh-port', type=int, default=2222, help='Loopback SSH port (default: 2222; 0 for automatic).')
    parser.add_argument('--no-ssh', action='store_true', help='Start the web console without the loopback SSH listener.')
    parser.add_argument('--email', default='admin@example.test', help='Pre-enrolled admin email (default: admin@example.test).')
    parser.add_argument('--dir', type=Path, help='Keep demo state in this directory instead of deleting it on exit.')
    parser.add_argument('--smoke-test', action='store_true', help='Verify local startup and sign-in, then exit.')
    args = parser.parse_args()
    try:
        return start_demo(args)
    except KeyboardInterrupt:
        return 130
    except (RuntimeError, OSError, ValueError, subprocess.SubprocessError) as error:
        print('cpgit dev-demo: ' + str(error), file=sys.stderr)
        return 1


if __name__ == '__main__':
    raise SystemExit(main())
