#!/usr/bin/env python3
"""Fresh Linux/systemd installer for cpgit.

Run with no arguments (or --interactive) for guided setup, or pass flags
non-interactively with --plan (default, read-only) and --apply (root).
Refuses existing installations and service accounts.
"""
import argparse
import errno
import getpass
import grp
import ipaddress
import json
import os
from pathlib import Path
import pwd
import re
import shlex
import shutil
import smtplib
import socket
import ssl
import stat
import subprocess
import sys
import time
import tomllib
import uuid

HERE = Path(__file__).resolve().parent
ROOT = HERE if (HERE / 'bin/gitsvc').exists() else HERE.parent
ACCOUNTS = ('gitctl', 'git', 'gitlookup', 'gitweb', 'gitfetch')
GROUPS = ('gitctl', 'gitdata', 'gitlookup', 'gitweb', 'gitfetch')
UNITS = (
    'gitsvc.service',
    'gitsvc-ssh.service',
    'gitsvc-web.service',
    'gitsvc-fetch.socket',
)
TARGETS = (
    '/etc/gitsvc',
    '/usr/local/bin/gitsvc',
    '/usr/local/libexec/gitsvc-login',
    '/usr/local/libexec/gitsvc',
    '/etc/systemd/system/gitsvc.service',
    '/etc/systemd/system/gitsvc-ssh.service',
    '/etc/systemd/system/gitsvc-web.service',
    '/etc/systemd/system/gitsvc.service.d',
    '/var/lib/gitsvc-web',
    '/run/gitsvc',
    '/run/gitsvc-fetch',
    '/var/lib/gitsvc-fetch',
    '/usr/local/libexec/gitsvc-askpass',
    '/etc/systemd/system/gitsvc-fetch.socket',
    '/etc/systemd/system/gitsvc-fetch@.service',
    '/etc/systemd/system/gitsvc.slice',
)
DEFAULT_VOLUME_IMAGE = Path('/var/lib/cpgit-data.ext4')
EXTRA_BIN_DIRS = ('/usr/sbin', '/sbin', '/usr/local/sbin', '/usr/bin', '/bin')
PLACEHOLDER_SERVERS = {'smtp.example.com', 'mail.example.com', 'example.com'}
PLACEHOLDER_CREDS = {'replace-me', 'changeme', 'your-password', 'your-username'}
SIZE_UNITS = {
    '': 1,
    'b': 1,
    'm': 1 << 20,
    'mb': 1 << 20,
    'mib': 1 << 20,
    'g': 1 << 30,
    'gb': 1 << 30,
    'gib': 1 << 30,
    't': 1 << 40,
    'tb': 1 << 40,
    'tib': 1 << 40,
}


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def find_cmd(name):
    parts = [p for p in os.environ.get('PATH', '').split(os.pathsep) if p]
    for extra in EXTRA_BIN_DIRS:
        if extra not in parts:
            parts.append(extra)
    return shutil.which(name, path=os.pathsep.join(parts))


def check_port(port, host='0.0.0.0', *, include_ipv6=False):
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as listener:
        listener.bind((host, port))
        if include_ipv6 and socket.has_ipv6:
            try:
                with socket.socket(socket.AF_INET6, socket.SOCK_STREAM) as ipv6:
                    ipv6.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 1)
                    ipv6.bind(('::', port))
            except OSError as exc:
                if exc.errno not in (errno.EAFNOSUPPORT, errno.EPROTONOSUPPORT, errno.EADDRNOTAVAIL):
                    raise


def resolve_git_path():
    standard = Path('/usr/bin/git')
    if standard.is_file() and not standard.is_symlink():
        return standard
    found = find_cmd('git')
    return Path(found).resolve() if found else None


def run(*args, redact_output=False, timeout=120):
    argv = [str(a) for a in args]
    result = subprocess.run(argv, capture_output=True, text=True, timeout=timeout)
    if result.returncode != 0:
        if redact_output:
            raise RuntimeError(
                f'Command failed: {argv[0]} (exit {result.returncode}); '
                'inspect the host before retrying. Existing files are retained.'
            )
        detail = (result.stderr or result.stdout or '').strip()
        if len(detail) > 400:
            detail = detail[-400:]
        cmd_label = ' '.join(argv[:3])
        suffix = f': {detail}' if detail else ''
        raise RuntimeError(
            f'Command failed ({cmd_label}, exit {result.returncode}){suffix}. '
            'Inspect the host before retrying; existing files are retained.'
        )
    return result.stdout


def real_ancestors(path):
    require(
        path.is_absolute() and '..' not in path.parts,
        'Use an absolute path without traversal.',
    )
    for p in (path, *path.parents):
        if p.exists() or p.is_symlink():
            require(
                not p.is_symlink(),
                'Symlinked installation paths are not supported: ' + str(p),
            )


def format_bytes(count):
    units = (('TiB', 1 << 40), ('GiB', 1 << 30), ('MiB', 1 << 20), ('KiB', 1 << 10))
    for label, scale in units:
        if count >= scale:
            return f'{count / scale:.1f} {label}'
    return f'{count} bytes'


def parse_size(text):
    raw = str(text).strip()
    match = re.fullmatch(r'(\d+)\s*([A-Za-z]*)', raw)
    require(
        match is not None,
        f'Invalid volume size "{text}". Use a whole size such as 20G, 50GiB, or 2048M.',
    )
    amount = int(match.group(1))
    unit = match.group(2).lower()
    require(
        unit in SIZE_UNITS,
        f'Unsupported volume size unit "{match.group(2)}". Use M, MiB, G, GiB, T, or TiB.',
    )
    total = amount * SIZE_UNITS[unit]
    require(total >= (1 << 30), 'Volume size must be at least 1 GiB (for example 20G).')
    require(total % 4096 == 0, 'Volume size must be a multiple of 4096 bytes.')
    return total


def normalize_domain(value):
    domain = value.strip().rstrip('.').lower()
    valid = (
        0 < len(domain) <= 253
        and '.' in domain
        and all(
            re.fullmatch(r'[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?', label) is not None
            for label in domain.split('.')
        )
    )
    require(valid, f'Invalid DNS hostname "{value}". Use a domain such as git.example.com.')
    return domain


def normalize_web_host(value, mode):
    host = normalize_domain(value)
    try:
        ipaddress.IPv4Address(host)
    except ipaddress.AddressValueError:
        return host
    require(mode != 'automatic', 'Automatic HTTPS requires a DNS hostname such as git.example.com.')
    return host


def valid_email(value):
    return re.fullmatch(r'[^\s<>@]+@[^\s<>@]+\.[^\s<>@]+', value.strip()) is not None


def validate_mail_dict(mail):
    require(isinstance(mail, dict), 'Invalid SMTP configuration format.')
    unknown = set(mail) - {'server', 'port', 'from', 'username', 'password', 'tls'}
    require(not unknown, 'Unknown SMTP configuration field(s): ' + ', '.join(sorted(unknown)))
    tls = mail.get('tls')
    require(
        tls in ('implicit', 'starttls'),
        'Production SMTP requires tls = "starttls" (port 587) or tls = "implicit" (port 465).',
    )
    server = mail.get('server')
    require(
        isinstance(server, str)
        and 0 < len(server.strip()) <= 253
        and not any(c.isspace() or ord(c) < 32 for c in server),
        'SMTP server must be a valid hostname or address.',
    )
    require(
        server.strip().lower() not in PLACEHOLDER_SERVERS,
        f'SMTP server "{server}" is still an example placeholder; configure your real SMTP relay.',
    )
    port = mail.get('port')
    require(
        isinstance(port, int) and not isinstance(port, bool) and 1 <= port <= 65535,
        'SMTP port must be an integer between 1 and 65535.',
    )
    sender = mail.get('from')
    require(
        isinstance(sender, str) and valid_email(sender),
        'SMTP "from" must be a valid email address.',
    )
    username = mail.get('username')
    password = mail.get('password')
    has_user = username is not None and username != ''
    has_pass = password is not None and password != ''
    require(
        has_user == has_pass,
        'Supply both SMTP username and password, or omit both for an unauthenticated relay.',
    )
    if has_user:
        require(
            isinstance(username, str) and isinstance(password, str),
            'SMTP username and password must be strings.',
        )
        require(
            username.strip().lower() not in PLACEHOLDER_CREDS
            and password.strip().lower() not in PLACEHOLDER_CREDS,
            'SMTP credentials still contain example placeholder values ("replace-me").',
        )
    cleaned = {
        'server': server.strip(),
        'port': port,
        'from': sender.strip(),
        'tls': tls,
    }
    if has_user:
        cleaned['username'] = username
        cleaned['password'] = password
    return cleaned


def render_mail_toml(mail):
    lines = [
        f'server = {json.dumps(mail["server"])}',
        f'port = {mail["port"]}',
        f'from = {json.dumps(mail["from"])}',
        f'tls = {json.dumps(mail["tls"])}',
    ]
    if mail.get('username'):
        lines.append(f'username = {json.dumps(mail["username"])}')
        lines.append(f'password = {json.dumps(mail["password"])}')
    text = '\n'.join(lines) + '\n'
    # Verify our generated TOML round-trips cleanly.
    require(tomllib.loads(text) == mail, 'Internal error generating mail.toml.')
    return text


def load_mail_config(path):
    real_ancestors(path)
    require(path.exists() or path.is_symlink(), f'SMTP config file not found: {path}')
    m = path.lstat()
    require(
        stat.S_ISREG(m.st_mode)
        and m.st_nlink == 1
        and (m.st_mode & 0o077) == 0
        and m.st_uid in (0, os.geteuid()),
        f'SMTP config {path} must be a private mode-0600 regular file owned by you or root '
        f'(fix with: sudo chmod 600 {path}).',
    )
    try:
        parsed = tomllib.loads(path.read_text(encoding='utf-8'))
    except (OSError, tomllib.TOMLDecodeError) as exc:
        raise RuntimeError(f'Could not parse SMTP config {path}: {exc}') from exc
    return validate_mail_dict(parsed)


def check_smtp_connection(mail, timeout=10):
    context = ssl.create_default_context()
    server = mail['server']
    port = mail['port']
    tls = mail['tls']
    try:
        if tls == 'implicit':
            client = smtplib.SMTP_SSL(server, port, timeout=timeout, context=context)
        else:
            client = smtplib.SMTP(server, port, timeout=timeout)
            client.ehlo()
            client.starttls(context=context)
            client.ehlo()
        try:
            if mail.get('username'):
                client.login(mail['username'], mail['password'])
            code, _ = client.noop()
            require(200 <= code < 300, f'SMTP server returned unexpected NOOP status {code}.')
        finally:
            try:
                client.quit()
            except smtplib.SMTPException:
                client.close()
    except smtplib.SMTPAuthenticationError as exc:
        raise RuntimeError(
            f'SMTP authentication failed at {server}:{port} (code {exc.smtp_code}). '
            'Check your SMTP username and password.'
        ) from exc
    except ssl.SSLError as exc:
        raise RuntimeError(
            f'SMTP TLS verification failed at {server}:{port} ({tls}): {exc}. '
            'Check whether your provider expects tls = "starttls" (587) or "implicit" (465).'
        ) from exc
    except (OSError, smtplib.SMTPException) as exc:
        raise RuntimeError(
            f'Could not reach SMTP server {server}:{port} ({tls}): {exc}.'
        ) from exc
    return f'{server}:{port} ({tls})'


def _nearest_existing_dir(path):
    for candidate in (path, *path.parents):
        if candidate.exists() or candidate.is_symlink():
            require(
                candidate.is_dir() and not candidate.is_symlink(),
                f'Parent path is not a real directory: {candidate}',
            )
            return candidate
    raise RuntimeError(f'No existing parent directory found for {path}.')


def validate_loopback_volume_plan(data_root, image_path, size_bytes, fstab_path=Path('/etc/fstab')):
    real_ancestors(data_root)
    real_ancestors(image_path)
    require(
        re.fullmatch(r'/[A-Za-z0-9_./-]+', str(data_root)) is not None,
        'Use a data-root without spaces, control characters or systemd specifiers.',
    )
    require(
        re.fullmatch(r'/[A-Za-z0-9_./-]+', str(image_path)) is not None,
        'Use a volume-image path without spaces, control characters or systemd specifiers.',
    )
    require(data_root != Path('/'), 'data-root cannot be /.')
    require(
        image_path != data_root
        and data_root not in image_path.parents
        and image_path not in data_root.parents,
        'volume-image and data-root cannot overlap.',
    )
    require(
        not image_path.exists() and not image_path.is_symlink(),
        f'Volume image already exists: {image_path}. Remove or inspect it, or omit --create-volume-size if already mounted.',
    )
    require(
        not os.path.ismount(data_root),
        f'{data_root} is already a mountpoint. Omit --create-volume-size to use the existing dedicated volume.',
    )
    if data_root.exists() or data_root.is_symlink():
        require(
            data_root.is_dir() and not data_root.is_symlink(),
            f'data-root exists and is not a directory: {data_root}',
        )
        require(
            not any(data_root.iterdir()),
            f'data-root {data_root} is not empty. Refusing to mount over existing files.',
        )
    parent = _nearest_existing_dir(image_path.parent)
    capacity = os.statvfs(parent)
    host_total = capacity.f_blocks * capacity.f_frsize
    host_free = capacity.f_bavail * capacity.f_frsize
    headroom = max(2 << 30, host_total // 10)
    require(
        host_free >= size_bytes + headroom,
        f'Insufficient free space on {parent} for a {format_bytes(size_bytes)} non-sparse image '
        f'({format_bytes(host_free)} free; need at least {format_bytes(size_bytes + headroom)} to keep host OS headroom).',
    )
    if fstab_path.is_file():
        for raw in fstab_path.read_text(encoding='utf-8', errors='replace').splitlines():
            line = raw.strip()
            if not line or line.startswith('#'):
                continue
            fields = line.split()
            if len(fields) >= 2 and (fields[0] == str(image_path) or fields[1] == str(data_root)):
                raise RuntimeError(
                    f'{fstab_path} already has an entry referencing {data_root} or {image_path}. '
                    'Inspect /etc/fstab before continuing.'
                )
    return host_free, host_total


def append_fstab_entry(fstab_path, entry):
    real_ancestors(fstab_path)
    original = fstab_path.read_text(encoding='utf-8') if fstab_path.exists() else ''
    meta = fstab_path.stat() if fstab_path.exists() else None
    prefix = original.rstrip('\n') + '\n' if original.strip() else ''
    updated = prefix + entry.rstrip('\n') + '\n'
    temp = fstab_path.with_name(f'.{fstab_path.name}.cpgit-{os.getpid()}.tmp')
    fd = os.open(temp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o644)
    try:
        with os.fdopen(fd, 'w', encoding='utf-8') as f:
            f.write(updated)
            f.flush()
            os.fsync(f.fileno())
        if meta is not None:
            os.chmod(temp, stat.S_IMODE(meta.st_mode))
            os.chown(temp, meta.st_uid, meta.st_gid)
        os.replace(temp, fstab_path)
    finally:
        if temp.exists():
            temp.unlink()


def _mkdir_traversable(path, mode=0o755):
    real_ancestors(path)
    missing = [p for p in reversed((path, *path.parents)) if not p.exists()]
    for directory in missing:
        directory.mkdir(mode=mode)
        os.chmod(directory, mode)


def create_loopback_volume(data_root, image_path, size_bytes, volume_id):
    validate_loopback_volume_plan(data_root, image_path, size_bytes)
    image_path.parent.mkdir(parents=True, exist_ok=True)
    real_ancestors(image_path)
    fd = os.open(image_path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
    try:
        os.posix_fallocate(fd, 0, size_bytes)
        os.fsync(fd)
    finally:
        os.close(fd)
    os.chown(image_path, 0, 0)
    os.chmod(image_path, 0o600)
    st = image_path.stat()
    require(
        st.st_size == size_bytes and st.st_blocks * 512 >= size_bytes,
        f'Volume image {image_path} was not fully allocated; refusing a sparse image.',
    )
    mkfs = find_cmd('mkfs.ext4')
    fallocate = find_cmd('fallocate')
    mount_cmd = find_cmd('mount')
    findmnt = find_cmd('findmnt')
    run(
        mkfs,
        '-q',
        '-F',
        '-m',
        '0',
        '-U',
        volume_id,
        '-E',
        'nodiscard,lazy_itable_init=0,lazy_journal_init=0',
        image_path,
    )
    # mke2fs must not undo the full host-space reservation.
    if image_path.stat().st_blocks * 512 < size_bytes:
        run(fallocate, '-l', str(size_bytes), image_path)
    require(
        image_path.stat().st_blocks * 512 >= size_bytes,
        f'Volume image {image_path} did not stay fully allocated after formatting.',
    )
    _mkdir_traversable(data_root, 0o755)
    mount_opts = 'loop,nodev,nosuid,noexec,noatime,nodiscard,X-fstrim.notrim'
    run(mount_cmd, '-o', mount_opts, image_path, data_root)
    require(
        os.path.ismount(data_root) and data_root.stat().st_dev != Path('/').stat().st_dev,
        f'Failed to verify dedicated mount at {data_root}.',
    )
    info = json.loads(
        run(findmnt, '--json', '--target', data_root, '--output', 'TARGET,SOURCE,FSTYPE,UUID')
    )['filesystems'][0]
    source = Path(info['source'])
    require(
        Path(info['target']) == data_root
        and info['fstype'] == 'ext4'
        and info.get('uuid') == volume_id
        and source.exists()
        and stat.S_ISBLK(source.stat().st_mode),
        f'Mounted loopback volume verification failed at {data_root}.',
    )
    fstab_line = f'{image_path} {data_root} ext4 {mount_opts} 0 0 # cpgit data volume'
    append_fstab_entry(Path('/etc/fstab'), fstab_line)
    capacity = os.statvfs(data_root)
    return capacity.f_bavail * capacity.f_frsize, capacity.f_blocks * capacity.f_frsize


def preflight(args, mail_data=None, smtp_verified=False):
    errors = []
    warnings = []

    def check(fn):
        try:
            return fn()
        except (RuntimeError, OSError, ValueError) as exc:
            errors.append(str(exc))
            return None

    if not (sys.platform.startswith('linux') and Path('/run/systemd/system').is_dir()):
        errors.append('This installer requires Linux with systemd.')

    required_cmds = [
        'git',
        'sshd',
        'ssh-keygen',
        'useradd',
        'usermod',
        'groupadd',
        'runuser',
        'systemctl',
        'systemd-analyze',
        'findmnt',
    ]
    if args.create_volume_size:
        required_cmds.extend(['mkfs.ext4', 'mount', 'fallocate'])
    missing_cmds = [cmd for cmd in required_cmds if find_cmd(cmd) is None]
    if missing_cmds:
        errors.append(
            'Missing prerequisite command(s): '
            + ', '.join(missing_cmds)
            + ' (for Debian/Ubuntu: sudo apt install git openssh-server e2fsprogs).'
        )

    sshd_path = find_cmd('sshd')
    git_path = resolve_git_path()

    binary = args.binary or (
        ROOT / 'bin/gitsvc' if (ROOT / 'bin/gitsvc').exists() else ROOT / 'target/release/gitsvc'
    )
    if not (binary.is_file() and not binary.is_symlink()):
        errors.append(
            f'Release binary not found at {binary}. '
            'Run "cargo build --release --locked" (or "bash scripts/package") or pass --binary PATH.'
        )

    domain = check(lambda: normalize_web_host(args.domain or '', args.mode))
    if domain:
        args.domain = domain

    admin_email = (args.admin_email or '').strip()
    if not valid_email(admin_email):
        errors.append(f'Invalid --admin-email "{args.admin_email}". Use a plain email address.')
    else:
        args.admin_email = admin_email

    if not (1 <= args.ssh_port <= 65535) or args.ssh_port in (80, 443, args.http_port):
        errors.append(
            f'Invalid --ssh-port {args.ssh_port}. Choose 1..65535 and do not conflict with web ports (80, 443, {args.http_port}).'
        )
    if not (1024 <= args.http_port <= 65535):
        errors.append(f'--http-port must be between 1024 and 65535 (got {args.http_port}).')

    volume_size = None
    volume_image = args.volume_image
    free = 0
    total = 0
    mount_source = None
    mount_fstype = None

    if args.create_volume_size:
        volume_size = check(lambda: parse_size(args.create_volume_size))
        if volume_size is not None:
            ok = check(
                lambda: validate_loopback_volume_plan(args.data_root, volume_image, volume_size)
            )
            if ok is not None:
                total = volume_size
                free = volume_size
    else:
        def check_existing_volume():
            real_ancestors(args.data_root)
            require(
                re.fullmatch(r'/[A-Za-z0-9_./-]+', str(args.data_root)) is not None,
                'Use a data-root without spaces, control characters or systemd specifiers.',
            )
            require(
                args.data_root.is_dir()
                and args.data_root != Path('/')
                and os.path.ismount(args.data_root),
                f'--data-root {args.data_root} is not a mounted dedicated filesystem. '
                'Attach and mount an ext4/XFS volume there, or pass --create-volume-size 20G '
                'on a single-disk server to create a fixed-size ext4 loopback volume.',
            )
            require(
                args.data_root.stat().st_dev != Path('/').stat().st_dev,
                f'{args.data_root} shares the root filesystem device. Mount a separate block filesystem '
                'or pass --create-volume-size 20G.',
            )
            findmnt = find_cmd('findmnt')
            require(findmnt is not None, 'Missing prerequisite command: findmnt.')
            mount = json.loads(
                run(findmnt, '--json', '--target', args.data_root, '--output', 'TARGET,SOURCE,FSTYPE')
            )['filesystems'][0]
            require(
                Path(mount['target']) == args.data_root and mount['fstype'] in ('ext4', 'xfs'),
                f'Unsupported filesystem at {args.data_root} ({mount["fstype"]}). '
                'The fresh installer supports a dedicated local ext4 or XFS filesystem only.',
            )
            source = Path(mount['source'])
            require(
                source.exists() and stat.S_ISBLK(source.stat().st_mode),
                f'The data filesystem at {args.data_root} must have a real bounded block-device source (got {source}).',
            )
            require(
                not any(p.name != 'lost+found' for p in args.data_root.iterdir()),
                f'The data volume at {args.data_root} is not empty. '
                'This installer will not adopt, overwrite or migrate existing data.',
            )
            capacity = os.statvfs(args.data_root)
            vol_total = capacity.f_blocks * capacity.f_frsize
            vol_free = capacity.f_bavail * capacity.f_frsize
            require(
                vol_total >= (1 << 30) and vol_free > max(256 << 20, vol_total // 100 * 15),
                f'The volume at {args.data_root} needs at least 1 GiB total and usable headroom '
                f'({format_bytes(vol_total)} total, {format_bytes(vol_free)} free).',
            )
            return vol_free, vol_total, str(source), mount['fstype']

        vol_info = check(check_existing_volume)
        if vol_info is not None:
            free, total, mount_source, mount_fstype = vol_info

    existing_targets = []
    for path in TARGETS:
        p = Path(path)
        if p.exists() or p.is_symlink():
            existing_targets.append(path)
        else:
            check(lambda p=p: real_ancestors(p))
    if existing_targets:
        errors.append(
            'Existing installation or unrelated file(s) found: '
            + ', '.join(existing_targets)
            + '. Use the upgrade runbook instead of the fresh installer.'
        )

    existing_accounts = []
    for name in ACCOUNTS:
        try:
            pwd.getpwnam(name)
            existing_accounts.append(name)
        except KeyError:
            pass
    if existing_accounts:
        errors.append(
            'Existing OS account(s) found: '
            + ', '.join(existing_accounts)
            + '; refusing to repurpose them.'
        )

    existing_groups = []
    for name in GROUPS:
        try:
            grp.getgrnam(name)
            existing_groups.append(name)
        except KeyError:
            pass
    if existing_groups:
        errors.append(
            'Existing OS group(s) found: '
            + ', '.join(existing_groups)
            + '; refusing to repurpose them.'
        )

    mail = None
    mail_toml = None
    if mail_data is not None:
        mail = check(lambda: validate_mail_dict(mail_data))
    elif args.mail_config is not None:
        mail = check(lambda: load_mail_config(args.mail_config))
    else:
        errors.append('Supply --mail-config PATH or run with --interactive.')

    if mail is not None:
        mail_toml = check(lambda: render_mail_toml(mail))
        if args.check_smtp:
            if check(lambda: check_smtp_connection(mail)) is not None:
                smtp_verified = True

    ports = [(args.ssh_port, '0.0.0.0', 'Git SSH')]
    if args.mode == 'automatic':
        ports.extend([(80, '0.0.0.0', 'HTTP redirect'), (443, '0.0.0.0', 'HTTPS / ACME')])
    else:
        ports.append((args.http_port, '127.0.0.1', 'Local web listener'))

    privileged_skipped = []
    for port, host, label in ports:
        if not (1 <= port <= 65535):
            continue
        try:
            check_port(port, host, include_ipv6=label in ('HTTP redirect', 'HTTPS / ACME'))
        except PermissionError:
            if not args.apply and os.geteuid() != 0 and port < 1024:
                privileged_skipped.append(str(port))
            else:
                errors.append(f'Permission denied binding port {port} ({label}); run with sudo.')
        except OSError as exc:
            if port in (80, 443):
                hint = ' Use --mode proxy --http-port PORT to coexist with this listener.'
            elif port == args.ssh_port:
                hint = ' Choose another port with --ssh-port.'
            else:
                hint = ' Choose another loopback port with --http-port.'
            errors.append(f'Port {port} ({label}) on {host} is unavailable: {exc.strerror or exc}.{hint}')

    if privileged_skipped:
        warnings.append(
            'Could not verify privileged port(s) '
            + ', '.join(privileged_skipped)
            + ' without root; re-run --plan with sudo to confirm they are free.'
        )

    if errors:
        formatted = '\n'.join(f'  {idx}. {msg}' for idx, msg in enumerate(errors, 1))
        raise RuntimeError(f'Preflight failed with {len(errors)} issue(s):\n{formatted}')

    return {
        'binary': binary,
        'free': free,
        'total': total,
        'mail': mail,
        'mail_toml': mail_toml,
        'volume_size': volume_size,
        'volume_image': volume_image,
        'mount_source': mount_source,
        'mount_fstype': mount_fstype,
        'sshd': sshd_path,
        'git': str(git_path) if git_path else '/usr/bin/git',
        'smtp_verified': smtp_verified,
        'warnings': warnings,
    }


def write(path, text, mode=0o644, uid=0, gid=0):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    real_ancestors(path)
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, mode)
    with os.fdopen(fd, 'w', encoding='utf-8') as f:
        f.write(text)
        f.flush()
        os.fsync(f.fileno())
    os.chown(path, uid, gid)
    os.chmod(path, mode)


def ssh_url_example(domain, ssh_port):
    if ssh_port == 22:
        return f'ssh://git@{domain}/my-project.git'
    return f'ssh://git@{domain}:{ssh_port}/my-project.git'


def format_plan_summary(args, plan):
    origin = 'https://' + args.domain
    lines = [
        'Preflight passed. Installation plan:',
        f'  Web console:    {origin}',
        f'  Admin email:    {args.admin_email}',
    ]
    if args.mode == 'automatic':
        ca_label = (
            'Let\'s Encrypt production (browser-trusted)'
            if args.acme_production
            else 'Let\'s Encrypt STAGING (untrusted – add --acme-production for real certificates)'
        )
        lines.append(f'  HTTPS mode:     automatic (ports 80/443, {ca_label})')
    else:
        lines.append(f'  Web listener:   http://127.0.0.1:{args.http_port} (browser sign-in requires HTTPS at {origin})')
    lines.append(f'  Git SSH port:   {args.ssh_port} (host administrative SSH is untouched)')
    if plan['volume_size']:
        lines.append(
            f'  Git storage:    create {format_bytes(plan["volume_size"])} non-sparse ext4 image at '
            f'{plan["volume_image"]}, mount at {args.data_root}, add /etc/fstab entry'
        )
    else:
        lines.append(
            f'  Git storage:    {args.data_root} ({plan["mount_fstype"]} on {plan["mount_source"]}, '
            f'{format_bytes(plan["total"])} total, {format_bytes(plan["free"])} free)'
        )
    mail = plan['mail']
    smtp_status = (
        'verified'
        if plan.get('smtp_verified')
        else 'syntax checked (pass --check-smtp to test live login)'
    )
    lines.append(
        f'  SMTP relay:     {mail["server"]}:{mail["port"]} ({mail["tls"]}, from {mail["from"]}; {smtp_status})'
    )
    lines.append('  OS identities:  5 new system accounts (' + ', '.join(ACCOUNTS) + ')')
    lines.append('  Systemd units:  ' + ', '.join(UNITS) + ' (+ gitsvc.slice, gitsvc-fetch@.service)')
    for warning in plan['warnings']:
        lines.append(f'  Warning:        {warning}')
    return '\n'.join(lines)


def format_post_install(args):
    origin = 'https://' + args.domain
    token_path = args.data_root / 'control/operator-token'
    lines = [
        '',
        'cpgit is installed and running.',
    ]
    if args.mode == 'proxy':
        lines.extend([
            f'  Local listener: http://127.0.0.1:{args.http_port}',
            f'  Browser URL:    {origin} (requires operator-configured HTTPS)',
        ])
        sign_in = f'Once HTTPS is configured, open {origin} and sign in with {args.admin_email}.'
    else:
        lines.append(f'  Web console:    {origin}')
        sign_in = f'Open {origin} and sign in with {args.admin_email}.'
    lines.extend([
        f'  Admin email:    {args.admin_email}',
        f'  Git SSH URL:    {ssh_url_example(args.domain, args.ssh_port)}',
        f'  Recovery token: {token_path} (owned by gitctl, mode 0600)',
        '',
        'Next steps:',
        f'  1. {sign_in}',
        '     If the 8-digit code does not arrive, inspect: sudo journalctl -u gitsvc -n 30',
        '  2. Open "SSH keys" in the console and add your personal public key (Ed25519 or RSA >= 3072-bit).',
        '  3. Click "New repository" to create an empty repository or import one from an HTTPS URL.',
        f'  4. Clone or push over SSH on port {args.ssh_port} (host SSH configuration was not changed).',
        '',
        'Check service health from the server:',
        f'  sudo runuser -u gitctl -- gitsvc status --token-file {token_path}',
    ])
    if args.mode == 'automatic' and not args.acme_production:
        lines.extend([
            '',
            'TLS certificate note (ACME staging active):',
            '  Your browser will warn until you enable production certificates:',
            '    sudo sed -i \'s/^acme_production = false$/acme_production = true/\' /etc/gitsvc/web.toml',
            '    sudo systemctl restart gitsvc-web',
        ])
    return '\n'.join(lines)


def install(args, plan):
    require(os.geteuid() == 0, '--apply must run as root. --plan is read-only.')
    os.umask(0o077)
    binary = plan['binary']
    sshd_path = plan['sshd']
    git_path = plan['git']
    volume_id = str(uuid.uuid4())

    if plan['volume_size']:
        _, total = create_loopback_volume(
            args.data_root, plan['volume_image'], plan['volume_size'], volume_id
        )
    else:
        total = plan['total']

    groupadd = find_cmd('groupadd')
    useradd = find_cmd('useradd')
    usermod = find_cmd('usermod')
    runuser = find_cmd('runuser')
    systemctl = find_cmd('systemctl')
    systemd_analyze = find_cmd('systemd-analyze')
    ssh_keygen = find_cmd('ssh-keygen')

    for name in GROUPS:
        run(groupadd, '--system', name)
    for name, group, shell in [
        ('gitctl', 'gitctl', '/usr/sbin/nologin'),
        ('git', 'gitdata', '/usr/local/libexec/gitsvc-login'),
        ('gitlookup', 'gitlookup', '/usr/sbin/nologin'),
        ('gitweb', 'gitweb', '/usr/sbin/nologin'),
        ('gitfetch', 'gitfetch', '/usr/sbin/nologin'),
    ]:
        run(
            useradd,
            '--system',
            '--no-create-home',
            '--home-dir',
            '/nonexistent',
            '--gid',
            group,
            '--shell',
            shell,
            name,
        )
    run(usermod, '--append', '--groups', 'gitdata,gitlookup,gitweb', 'gitctl')
    # No usable password hash; public-key authentication remains the only method.
    run(usermod, '--password', '*', 'git')
    daemon, worker, lookup, web, fetch = [pwd.getpwnam(n) for n in ACCOUNTS]
    require(
        len({p.pw_uid for p in (daemon, worker, lookup, web, fetch)}) == 5,
        'Service UIDs are not distinct.',
    )
    git_gid = grp.getgrnam('gitdata').gr_gid
    lookup_gid = grp.getgrnam('gitlookup').gr_gid
    web_gid = grp.getgrnam('gitweb').gr_gid

    executable = Path('/usr/local/bin/gitsvc')
    _mkdir_traversable(executable.parent, 0o755)
    fd = os.open(executable, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o755)
    with os.fdopen(fd, 'wb') as out, binary.open('rb') as source:
        shutil.copyfileobj(source, out)
        out.flush()
        os.fsync(out.fileno())
    os.chmod(executable, 0o755)
    os.chown(executable, 0, 0)
    _mkdir_traversable(Path('/usr/local/libexec'), 0o755)
    Path('/usr/local/libexec/gitsvc-login').symlink_to(executable)
    Path('/usr/local/libexec/gitsvc-askpass').symlink_to(executable)

    os.chown(args.data_root, daemon.pw_uid, git_gid)
    os.chmod(args.data_root, 0o750)
    write(args.data_root / '.volume-id', volume_id + '\n', 0o640, daemon.pw_uid, git_gid)

    config = (ROOT / 'config/gitsvc.example.toml').read_text(encoding='utf-8')
    min_free = min(5 << 30, total // 100 * 15)
    changes = {
        'data_root = "/var/lib/gitsvc"': 'data_root = ' + json.dumps(str(args.data_root)),
        'git = "/usr/bin/git"': 'git = ' + json.dumps(git_path),
        'daemon_uid = 2000': f'daemon_uid = {daemon.pw_uid}',
        'git_uid = 2001': f'git_uid = {worker.pw_uid}',
        'lookup_uid = 2002': f'lookup_uid = {lookup.pw_uid}',
        'git_gid = 2001': f'git_gid = {git_gid}',
        'lookup_gid = 2002': f'lookup_gid = {lookup_gid}',
        'public_ssh_host = "git.example.com"': 'public_ssh_host = ' + json.dumps(args.domain),
        'public_ssh_port = 22': f'public_ssh_port = {args.ssh_port}',
        'storage_boundary_confirmed = false': 'storage_boundary_confirmed = true',
        'minimum_free_bytes = 5368709120': f'minimum_free_bytes = {min_free}',
    }
    for old, new in changes.items():
        require(old in config, 'Configuration template changed: ' + old)
        config = config.replace(old, new)
    config += (
        f'\nvolume_id = "{volume_id}"\n'
        f'web_uid = {web.pw_uid}\n'
        f'web_gid = {web_gid}\n'
        f'web_mail_file = "/etc/gitsvc/mail.toml"\n'
        f'fetch_socket = "/run/gitsvc-fetch/fetch.sock"\n'
    )
    _mkdir_traversable(Path('/etc/gitsvc'), 0o755)
    write('/etc/gitsvc/config.toml', config)
    write('/etc/gitsvc/mail.toml', plan['mail_toml'], 0o600, daemon.pw_uid, daemon.pw_gid)

    origin = 'https://' + args.domain
    listen = '0.0.0.0:443' if args.mode == 'automatic' else f'127.0.0.1:{args.http_port}'
    web_config = (
        f'listen = "{listen}"\n'
        f'public_origin = "{origin}"\n'
        f'socket = "/run/gitsvc/web.sock"\n'
        f'daemon_uid = {daemon.pw_uid}\n'
        f'automatic_https = {str(args.mode == "automatic").lower()}\n'
    )
    if args.mode == 'automatic':
        web_config += (
            f'acme_email = {json.dumps(args.admin_email)}\n'
            f'acme_cache = "/var/lib/gitsvc-web/acme"\n'
            f'acme_production = {str(args.acme_production).lower()}\n'
        )
    write('/etc/gitsvc/web.toml', web_config)

    runtime = Path('/run/gitsvc')
    runtime.mkdir(mode=0o711)
    os.chown(runtime, daemon.pw_uid, git_gid)
    os.chmod(runtime, 0o711)
    home = args.data_root / 'git-home'
    home.mkdir()
    os.chown(home, 0, 0)
    os.chmod(home, 0o755)
    run(usermod, '--home', home, 'git')
    run(executable, 'install-hooks')

    hostkeys = args.data_root / 'ssh-host-keys'
    hostkeys.mkdir()
    os.chmod(hostkeys, 0o700)
    run(ssh_keygen, '-q', '-t', 'ed25519', '-N', '', '-f', hostkeys / 'ssh_host_ed25519_key')
    ssh_config = (
        (ROOT / 'packaging/sshd_config')
        .read_text(encoding='utf-8')
        .replace('Port 2222', f'Port {args.ssh_port}')
        .replace('/var/lib/gitsvc', str(args.data_root))
    )
    write('/etc/gitsvc/sshd_config', ssh_config)
    _mkdir_traversable(Path('/run/sshd'), 0o755)
    run(sshd_path, '-t', '-f', '/etc/gitsvc/sshd_config')

    unit_files = (
        'gitsvc.service',
        'gitsvc-ssh.service',
        'gitsvc-web.service',
        'gitsvc-fetch.socket',
        'gitsvc-fetch@.service',
        'gitsvc.slice',
    )
    for name in unit_files:
        text = (ROOT / 'packaging/systemd' / name).read_text(encoding='utf-8')
        # Only Git data paths change; the web certificate state directory remains separate.
        text = (
            text.replace('/var/lib/gitsvc/source-fetch', str(args.data_root) + '/source-fetch')
            .replace('/var/lib/gitsvc\n', str(args.data_root) + '\n')
            .replace('/var/lib/gitsvc ', str(args.data_root) + ' ')
            .replace('/var/lib/gitsvc/repos', str(args.data_root) + '/repos')
            .replace('/var/lib/gitsvc/locks', str(args.data_root) + '/locks')
        )
        if name == 'gitsvc-ssh.service' and sshd_path != '/usr/sbin/sshd':
            text = text.replace('/usr/sbin/sshd', sshd_path)
        write('/etc/systemd/system/' + name, text)
    _mkdir_traversable(Path('/etc/systemd/system/gitsvc.service.d'), 0o755)
    write(
        '/etc/systemd/system/gitsvc.service.d/30-web-mail.conf',
        (ROOT / 'packaging/systemd/gitsvc-web-mail.conf').read_text(encoding='utf-8'),
    )

    bootstrap = json.loads(
        run(runuser, '-u', 'gitctl', '--', executable, 'init', '--admin-email', args.admin_email, redact_output=True)
    )
    fetch_root = args.data_root / 'source-fetch'
    fetch_root.mkdir(mode=0o700)
    os.chown(fetch_root, fetch.pw_uid, fetch.pw_gid)
    os.chmod(fetch_root, 0o700)
    _mkdir_traversable(Path('/var/lib/gitsvc-fetch'), 0o755)
    fetch_config = (
        (ROOT / 'config/fetch.example.toml')
        .read_text(encoding='utf-8')
        .replace('git = "/usr/bin/git"', 'git = ' + json.dumps(git_path))
        .replace('daemon_uid = 2000', f'daemon_uid = {daemon.pw_uid}')
        .replace('worker_uid = 2004', f'worker_uid = {fetch.pw_uid}')
        .replace('minimum_free_bytes = 5368709120', f'minimum_free_bytes = {min_free}')
    )
    write('/etc/gitsvc/fetch.toml', fetch_config, 0o640, 0, fetch.pw_gid)
    # Keep the recovery credential daemon-private. Never print it or put it in argv.
    write(
        args.data_root / 'control/operator-token',
        bootstrap['token'] + '\n',
        0o600,
        daemon.pw_uid,
        daemon.pw_gid,
    )
    run(systemd_analyze, 'verify', *('/etc/systemd/system/' + name for name in unit_files))
    run(systemctl, 'daemon-reload')
    run(systemctl, 'enable', '--now', *UNITS)

    for _ in range(50):
        result = subprocess.run(
            [
                runuser,
                '-u',
                'gitctl',
                '--',
                str(executable),
                'status',
                '--token-file',
                str(args.data_root / 'control/operator-token'),
            ],
            capture_output=True,
            text=True,
            timeout=15,
        )
        if result.returncode == 0:
            break
        time.sleep(0.2)
    else:
        raise RuntimeError(
            'Units were installed, but daemon readiness failed. '
            'Inspect "sudo systemctl status gitsvc" and "sudo journalctl -u gitsvc -n 40". '
            'Retained state was not removed.'
        )

    inactive = []
    for _ in range(15):
        inactive = []
        for unit in UNITS:
            check_unit = subprocess.run(
                [systemctl, 'is-active', unit], capture_output=True, text=True, timeout=10
            )
            if check_unit.returncode != 0:
                inactive.append(unit)
        if not inactive:
            break
        time.sleep(0.2)
    if inactive:
        logs = ' '.join(f'-u {u}' for u in inactive)
        raise RuntimeError(
            'Installed, but unit(s) did not stay active: '
            + ', '.join(inactive)
            + f'. Inspect with: sudo journalctl {logs} -n 40. Retained state was not removed.'
        )

    print(format_post_install(args))


def _prompt(label, default=None, validator=None, secret=False):
    while True:
        suffix = f' [{default}]' if default is not None and not secret else ''
        prompt_text = f'{label}{suffix}: '
        raw = getpass.getpass(prompt_text) if secret else input(prompt_text)
        value = raw if secret else raw.strip()
        if not value and default is not None:
            value = default
        if validator is None:
            return value
        try:
            return validator(value)
        except (RuntimeError, ValueError) as exc:
            print(f'  -> {exc}')


def _prompt_yes_no(label, default=False):
    hint = '[Y/n]' if default else '[y/N]'
    while True:
        raw = input(f'{label} {hint}: ').strip().lower()
        if not raw:
            return default
        if raw in ('y', 'yes'):
            return True
        if raw in ('n', 'no'):
            return False
        print('  -> Please answer y or n.')


def prompt_port(label, preferred, host, minimum, excluded):
    def validate(value):
        require(re.fullmatch(r'[0-9]{1,5}', value) is not None, f'Enter a port from {minimum} to 65535.')
        port = int(value)
        require(minimum <= port <= 65535, f'Enter a port from {minimum} to 65535.')
        require(port not in excluded, f'Port {port} is reserved by this installation.')
        try:
            check_port(port, host)
        except OSError as exc:
            raise RuntimeError(f'Port {port} on {host} is unavailable: {exc.strerror or exc}.') from exc
        return port

    default = None
    for candidate in range(max(minimum, preferred), min(preferred + 10, 65536)):
        try:
            validate(str(candidate))
        except RuntimeError:
            continue
        default = str(candidate)
        break
    return _prompt(label, default=default, validator=validate)


def prompt_web_mode(args):
    print('\nHow should people open cpgit in their browser?')
    unavailable = []
    for port in (80, 443):
        try:
            check_port(port, include_ipv6=True)
        except OSError:
            unavailable.append(port)
    if unavailable:
        status = ' and '.join(str(port) for port in unavailable)
        print(f'  Standard HTTPS setup requires both ports. Unavailable: {status}.')
    else:
        print('  TCP ports 80 and 443 are available on this server.')
        if _prompt_yes_no(
            'Make cpgit this server’s main HTTPS site with Let’s Encrypt (ports 80 and 443)?',
            default=args.mode == 'automatic',
        ):
            return 'automatic'
    print('  cpgit will listen on a local port. Browser sign-in becomes available after you set up HTTPS.')
    return 'proxy'


def _prompt_mail():
    print('\nSMTP relay (required for emailed 8-digit sign-in codes):')
    if _prompt_yes_no('Do you already have a mode-0600 mail.toml file on this host?', default=False):
        while True:
            raw = _prompt('Path to existing mail.toml', default='/root/cpgit-mail.toml')
            path = Path(raw)
            try:
                mail = load_mail_config(path)
            except (RuntimeError, OSError) as exc:
                print(f'  -> {exc}')
                continue
            verified = False
            if _prompt_yes_no('Test SMTP TLS and login now (no email is sent)?', default=True):
                try:
                    summary = check_smtp_connection(mail)
                    print(f'  OK: Connected and authenticated to {summary}.')
                    verified = True
                except RuntimeError as exc:
                    print(f'  -> {exc}')
                    if _prompt_yes_no('Choose another file or edit it and retry?', default=True):
                        continue
            return path, mail, verified
    while True:
        server = _prompt('SMTP server hostname (e.g. smtp.postmarkapp.com)', validator=lambda v: (
            v if v and v.lower() not in PLACEHOLDER_SERVERS else (_ for _ in ()).throw(RuntimeError('Enter your real SMTP server hostname.'))
        ))
        tls = _prompt(
            'TLS mode ("starttls" for port 587, or "implicit" for port 465)',
            default='starttls',
            validator=lambda v: v.lower() if v.lower() in ('starttls', 'implicit') else (_ for _ in ()).throw(RuntimeError('Choose "starttls" or "implicit".')),
        )
        default_port = '465' if tls == 'implicit' else '587'
        port = _prompt(
            'SMTP port',
            default=default_port,
            validator=lambda v: int(v) if v.isdigit() and 1 <= int(v) <= 65535 else (_ for _ in ()).throw(RuntimeError('Enter a port from 1 to 65535.')),
        )
        sender = _prompt(
            'From email address',
            validator=lambda v: v if valid_email(v) else (_ for _ in ()).throw(RuntimeError('Enter a valid email address.')),
        )
        username = _prompt('SMTP username (leave blank if your relay does not use auth)', default='')
        password = ''
        if username:
            password = _prompt('SMTP password (input hidden)', secret=True)
        candidate = {'server': server, 'port': port, 'from': sender, 'tls': tls}
        if username or password:
            candidate['username'] = username
            candidate['password'] = password
        try:
            mail = validate_mail_dict(candidate)
        except RuntimeError as exc:
            print(f'  -> {exc}')
            continue
        if _prompt_yes_no('Test SMTP TLS and login now (no email is sent)?', default=True):
            try:
                summary = check_smtp_connection(mail)
                print(f'  OK: Connected and authenticated to {summary}.')
                return None, mail, True
            except RuntimeError as exc:
                print(f'  -> {exc}')
                if _prompt_yes_no('Edit SMTP settings and retry?', default=True):
                    continue
                return None, mail, False
        return None, mail, False


def interactive_flow(args):
    print('cpgit fresh-server installer (interactive mode)')
    print('You can cancel before applying the cpgit installation.\n')

    args.mode = prompt_web_mode(args)
    args.domain = _prompt(
        'Hostname people will use for cpgit (e.g. git.example.com)'
        if args.mode == 'automatic'
        else 'Hostname or IPv4 address people will use after you set up HTTPS',
        default=args.domain,
        validator=lambda value: normalize_web_host(value, args.mode),
    )
    args.admin_email = _prompt(
        'Administrator email (receives sign-in codes)',
        default=args.admin_email,
        validator=lambda v: v.strip() if valid_email(v) else (_ for _ in ()).throw(RuntimeError('Enter a valid email address.')),
    )

    if args.mode == 'automatic':
        print(f'  Point {args.domain} at this server and make ports 80 and 443 reachable.')
        args.acme_production = _prompt_yes_no(
            'Request trusted production Let\'s Encrypt certificates? (Accepts Let\'s Encrypt terms; answer "n" for staging)',
            default=True,
        )
    else:
        args.acme_production = False
        args.http_port = prompt_port(
            'Local port for the cpgit web listener', args.http_port, '127.0.0.1', 1024, {args.ssh_port},
        )

    args.ssh_port = prompt_port(
        'Git SSH port (host admin SSH on port 22 stays untouched)',
        args.ssh_port, '0.0.0.0', 1, {80, 443, args.http_port},
    )

    print('\nGit data storage:')
    print('  cpgit requires a dedicated ext4/XFS filesystem so Git writes can never fill /.')
    args.data_root = _prompt(
        'Git data mount path',
        default=str(args.data_root or '/srv/cpgit'),
        validator=lambda v: Path(v) if Path(v).is_absolute() and v != '/' else (_ for _ in ()).throw(RuntimeError('Enter an absolute path such as /srv/cpgit.')),
    )
    if os.path.ismount(args.data_root):
        print(f'  Detected existing mountpoint at {args.data_root}.')
        args.create_volume_size = None
    else:
        print(f'  {args.data_root} is not currently a separate mountpoint.')
        if _prompt_yes_no(
            'Create a fixed-size non-sparse ext4 loopback volume automatically (recommended for single-disk servers)?',
            default=True,
        ):
            args.create_volume_size = _prompt(
                'Volume size (e.g. 20G, 50G)',
                default=args.create_volume_size or '20G',
                validator=lambda v: (parse_size(v), v.strip())[1],
            )
            args.volume_image = _prompt(
                'Loopback image file path',
                default=str(args.volume_image),
                validator=lambda v: Path(v) if Path(v).is_absolute() else (_ for _ in ()).throw(RuntimeError('Enter an absolute file path.')),
            )
        else:
            print(
                f'Attach and mount a dedicated ext4 or XFS filesystem at {args.data_root}, '
                'then re-run this installer. No changes were made.'
            )
            return 1

    mail_path, mail_data, smtp_verified = _prompt_mail()
    args.mail_config = mail_path
    # Avoid double-checking SMTP in preflight if interactive mode just checked it.
    args.check_smtp = False

    print('\nRunning read-only preflight checks...\n')
    args.apply = False
    plan = preflight(args, mail_data=mail_data, smtp_verified=smtp_verified)
    print(format_plan_summary(args, plan))

    if os.geteuid() != 0:
        print('\nRead-only preflight passed, but applying requires root.')
        print('Re-run this installer with sudo to apply:')
        print(f'  sudo python3 {shlex.quote(sys.argv[0])} --interactive')
        return 0

    print('')
    if not _prompt_yes_no('Apply this installation on this host now?', default=False):
        print('Installation cancelled. No changes were made.')
        return 0

    args.apply = True
    install(args, preflight(args, mail_data=mail_data, smtp_verified=smtp_verified))
    return 0


def build_parser():
    parser = argparse.ArgumentParser(
        description=__doc__,
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog=(
            'Examples:\n'
            '  Guided interactive setup:\n'
            '    sudo python3 install.py\n\n'
            '  Single-disk server (creates a fixed 20 GiB ext4 loopback volume):\n'
            '    sudo python3 install.py --plan --check-smtp \\\n'
            '      --data-root /srv/cpgit --create-volume-size 20G \\\n'
            '      --domain git.example.com --admin-email you@example.com \\\n'
            '      --mail-config /root/cpgit-mail.toml\n\n'
            '  Existing dedicated mounted volume:\n'
            '    sudo python3 install.py --apply --acme-production \\\n'
            '      --data-root /srv/cpgit --domain git.example.com \\\n'
            '      --admin-email you@example.com --mail-config /root/cpgit-mail.toml\n'
        ),
    )
    parser.add_argument(
        '--interactive',
        action='store_true',
        help='Guided interactive installation wizard (also the default when run with no flags in a terminal).',
    )
    parser.add_argument(
        '--data-root',
        type=Path,
        help='Mountpoint for dedicated Git storage (for example /srv/cpgit).',
    )
    parser.add_argument(
        '--create-volume-size',
        help='Opt-in: allocate a non-sparse ext4 loopback image of this size (for example 20G), mount it at --data-root, and add it to /etc/fstab.',
    )
    parser.add_argument(
        '--volume-image',
        type=Path,
        default=DEFAULT_VOLUME_IMAGE,
        help=f'Path for the loopback image when --create-volume-size is used (default: {DEFAULT_VOLUME_IMAGE}).',
    )
    parser.add_argument('--domain', help='Public DNS hostname for the web console and Git clone URLs.')
    parser.add_argument('--admin-email', help='Administrator email address for browser sign-in codes.')
    parser.add_argument('--mail-config', type=Path, help='Private mode-0600 SMTP TOML file.')
    parser.add_argument(
        '--check-smtp',
        action='store_true',
        help='Test live SMTP TLS handshake and authentication during preflight (sends no email).',
    )
    parser.add_argument(
        '--mode',
        choices=('automatic', 'proxy'),
        default='automatic',
        help='HTTPS mode: "automatic" (ports 80/443 with Let\'s Encrypt) or "proxy" (loopback HTTP behind your HTTPS proxy).',
    )
    parser.add_argument(
        '--http-port',
        type=int,
        default=8080,
        help='Loopback HTTP port in proxy mode (default: 8080).',
    )
    parser.add_argument(
        '--ssh-port',
        type=int,
        default=2222,
        help='Dedicated Git SSH port; host SSH on port 22 is untouched (default: 2222).',
    )
    parser.add_argument('--binary', type=Path, help='Path to the compiled gitsvc release binary.')
    parser.add_argument(
        '--acme-production',
        action='store_true',
        help='Request trusted certificates from the production CA, accepting its terms for this installation.',
    )
    group = parser.add_mutually_exclusive_group()
    group.add_argument('--plan', action='store_true', help='Read-only preflight (the default).')
    group.add_argument(
        '--apply',
        action='store_true',
        help='Install on this fresh host and start the services.',
    )
    return parser


def main(argv=None):
    parser = build_parser()
    raw_argv = sys.argv[1:] if argv is None else list(argv)
    args = parser.parse_args(raw_argv)

    try:
        if args.interactive or (not raw_argv and sys.stdin.isatty()):
            return interactive_flow(args)

        missing = [
            flag
            for flag, value in (
                ('--data-root', args.data_root),
                ('--domain', args.domain),
                ('--admin-email', args.admin_email),
                ('--mail-config', args.mail_config),
            )
            if value is None
        ]
        if missing:
            parser.error(
                'Missing required argument(s): '
                + ', '.join(missing)
                + '. Pass them explicitly, or run with --interactive for guided setup.'
            )

        plan = preflight(args)
        print(format_plan_summary(args, plan))
        if args.apply:
            install(args, plan)
        else:
            print('\nRead-only plan complete. No changes were made.')
            apply_hint = 'Re-run with --apply'
            if args.mode == 'automatic' and not args.acme_production:
                apply_hint += ' --acme-production'
            print(f'{apply_hint} (as root) to install files, OS identities, and systemd units.')
    except (EOFError, KeyboardInterrupt):
        print('\ncpgit installer: cancelled.', file=sys.stderr)
        return 130
    except (RuntimeError, OSError, ValueError, subprocess.TimeoutExpired) as error:
        print('cpgit installer: ' + str(error), file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
