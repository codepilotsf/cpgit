#!/usr/bin/env python3
"""Read-only installer and local demo guards; never creates host accounts, units or mounts."""
import importlib.util
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('cpgit_installer', ROOT / 'scripts/install.py')
installer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(installer)


class InstallationGuards(unittest.TestCase):
    def test_guided_web_mode_checks_both_standard_ports_first(self):
        args = installer.build_parser().parse_args([])
        for unavailable in (80, 443):
            with self.subTest(port=unavailable), mock.patch.object(installer, 'check_port') as probe:
                def check(port, **_):
                    if port == unavailable:
                        raise OSError('in use')

                probe.side_effect = check
                with mock.patch('builtins.print'), mock.patch.object(installer, '_prompt_yes_no') as ask:
                    self.assertEqual(installer.prompt_web_mode(args), 'proxy')
                    ask.assert_not_called()
                self.assertEqual(
                    probe.call_args_list,
                    [mock.call(80, include_ipv6=True), mock.call(443, include_ipv6=True)],
                )

        for accept_primary, mode in ((True, 'automatic'), (False, 'proxy')):
            with self.subTest(accept_primary=accept_primary), mock.patch('builtins.print'), mock.patch.object(
                installer, 'check_port'
            ), mock.patch.object(installer, '_prompt_yes_no', return_value=accept_primary):
                self.assertEqual(installer.prompt_web_mode(args), mode)

    def test_local_install_reports_listener_and_https_requirement(self):
        args = installer.build_parser().parse_args([
            '--mode', 'proxy', '--http-port', '8443', '--domain', 'git.example.test',
            '--admin-email', 'admin@example.test', '--data-root', '/srv/cpgit',
        ])
        summary = installer.format_post_install(args)
        self.assertIn('Local listener: http://127.0.0.1:8443', summary)
        self.assertIn('Once HTTPS is configured, open https://git.example.test', summary)
        self.assertNotIn('Caddyfile', summary)

    def test_guided_port_rejects_a_live_listener_and_suggests_free_port(self):
        with socket.socket() as occupied:
            occupied.bind(('127.0.0.1', 0))
            occupied.listen()
            port = occupied.getsockname()[1]

            def choose(_, default, validator):
                with self.assertRaisesRegex(RuntimeError, f'Port {port} .*unavailable'):
                    validator(str(port))
                self.assertNotEqual(int(default), port)
                return validator(default)

            with mock.patch.object(installer, '_prompt', side_effect=choose):
                chosen = installer.prompt_port('Proxy port', port, '127.0.0.1', 1024, set())
                self.assertGreaterEqual(chosen, 1024)

    def test_existing_file_and_symlink_are_preserved(self):
        with tempfile.TemporaryDirectory(prefix='cpgit-install-') as directory:
            root = Path(directory)
            target = root / 'private'
            installer.write(target, 'retained', 0o600, os.getuid(), os.getgid())
            with self.assertRaises(FileExistsError):
                installer.write(target, 'overwrite', 0o600, os.getuid(), os.getgid())
            self.assertEqual(target.read_text(), 'retained')
            link = root / 'alias'
            link.symlink_to(target)
            with self.assertRaises(RuntimeError):
                installer.write(link, 'overwrite', 0o600, os.getuid(), os.getgid())
            self.assertEqual(target.read_text(), 'retained')
            self.assertEqual(target.stat().st_mode & 0o777, 0o600)

    def test_paths_reject_symlinked_ancestors_and_traversal(self):
        with tempfile.TemporaryDirectory(prefix='cpgit-install-') as directory:
            root = Path(directory)
            (root / 'real').mkdir()
            (root / 'alias').symlink_to(root / 'real')
            with self.assertRaises(RuntimeError):
                installer.real_ancestors(root / 'alias/child')
            with self.assertRaises(RuntimeError):
                installer.real_ancestors(root / 'real/../child')
            with self.assertRaises(RuntimeError):
                installer.real_ancestors(Path('relative/path'))

    def test_package_has_separate_web_and_daemon_permissions(self):
        # Verify the actual packaged boundaries without mutating this host.
        unit = (ROOT / 'packaging/systemd/gitsvc-web.service').read_text()
        self.assertIn('User=gitweb', unit)
        self.assertIn('InaccessiblePaths=/var/lib/gitsvc', unit)
        self.assertNotIn('SupplementaryGroups=gitdata', unit)
        daemon = (ROOT / 'packaging/systemd/gitsvc.service').read_text()
        self.assertIn('RestrictAddressFamilies=AF_UNIX\n', daemon)
        web_mail = (ROOT / 'packaging/systemd/gitsvc-web-mail.conf').read_text()
        self.assertIn('SupplementaryGroups=gitweb', web_mail)
        self.assertIn('RestrictAddressFamilies=\n', web_mail)

    def test_parse_size_and_domain_normalization(self):
        self.assertEqual(installer.parse_size('20G'), 20 << 30)
        self.assertEqual(installer.parse_size('20gib'), 20 << 30)
        self.assertEqual(installer.parse_size('2048M'), 2048 << 20)
        self.assertEqual(installer.parse_size('1T'), 1 << 40)
        for bad in ('0', '512M', '1.5G', '20X', '-5G', '1073741825'):
            with self.assertRaises(RuntimeError, msg=bad):
                installer.parse_size(bad)
        self.assertEqual(installer.normalize_domain(' Git.Example.COM. '), 'git.example.com')
        self.assertEqual(installer.normalize_web_host('192.0.2.10', 'proxy'), '192.0.2.10')
        with self.assertRaisesRegex(RuntimeError, 'Automatic HTTPS requires a DNS hostname'):
            installer.normalize_web_host('192.0.2.10', 'automatic')
        for bad in ('localhost', '-bad.example.com', 'bad..example.com', 'has space.com', ''):
            with self.assertRaises(RuntimeError, msg=bad):
                installer.normalize_domain(bad)

    def test_mail_config_validation_and_redacted_errors(self):
        valid = {
            'server': 'smtp.mailhost.test',
            'port': 587,
            'from': 'cpgit@mailhost.test',
            'tls': 'starttls',
            'username': 'apikey',
            'password': 'super-secret-value',
        }
        cleaned = installer.validate_mail_dict(valid)
        self.assertEqual(cleaned['server'], 'smtp.mailhost.test')
        rendered = installer.render_mail_toml(cleaned)
        self.assertIn('tls = "starttls"', rendered)

        for mutated in (
            {**valid, 'server': 'smtp.example.com'},
            {**valid, 'password': 'replace-me'},
            {**valid, 'username': 'replace-me'},
            {**valid, 'tls': 'plain'},
            {**valid, 'port': True},
            {**valid, 'password': ''},
            {**valid, 'extra': 'nope'},
        ):
            with self.assertRaises(RuntimeError):
                installer.validate_mail_dict(mutated)

        with tempfile.TemporaryDirectory(prefix='cpgit-mail-') as directory:
            root = Path(directory)
            mail_file = root / 'mail.toml'
            mail_file.write_text(rendered)
            mail_file.chmod(0o644)
            with self.assertRaises(RuntimeError):
                installer.load_mail_config(mail_file)
            mail_file.chmod(0o600)
            loaded = installer.load_mail_config(mail_file)
            self.assertEqual(loaded, cleaned)

        # Unreachable port produces a clean error without exposing the SMTP password.
        with socket.socket() as closed:
            closed.bind(('127.0.0.1', 0))
            unused_port = closed.getsockname()[1]
        with self.assertRaises(RuntimeError) as ctx:
            installer.check_smtp_connection(
                {**valid, 'server': '127.0.0.1', 'port': unused_port}, timeout=2
            )
        self.assertNotIn('super-secret-value', str(ctx.exception))

    def test_loopback_volume_plan_guards_and_fstab_append(self):
        with tempfile.TemporaryDirectory(prefix='cpgit-vol-') as directory:
            root = Path(directory)
            data_root = root / 'mnt-cpgit'
            image = root / 'cpgit-data.ext4'
            fstab = root / 'fstab'
            fstab.write_text('# existing\nUUID=1234 / ext4 defaults 0 1\n')

            # Reject oversized image that leaves no host headroom.
            with self.assertRaises(RuntimeError):
                installer.validate_loopback_volume_plan(data_root, image, 1 << 50, fstab_path=fstab)

            # Reject existing non-empty data_root.
            data_root.mkdir()
            (data_root / 'existing.txt').write_text('keep')
            with self.assertRaises(RuntimeError):
                installer.validate_loopback_volume_plan(data_root, image, 1 << 30, fstab_path=fstab)
            (data_root / 'existing.txt').unlink()

            # Reject existing image file.
            image.write_text('occupied')
            with self.assertRaises(RuntimeError):
                installer.validate_loopback_volume_plan(data_root, image, 1 << 30, fstab_path=fstab)
            image.unlink()

            # Reject overlapping image inside data_root.
            with self.assertRaises(RuntimeError):
                installer.validate_loopback_volume_plan(
                    data_root, data_root / 'nested.ext4', 1 << 30, fstab_path=fstab
                )

            # Reject duplicate fstab target.
            fstab.write_text(f'{image} {data_root} ext4 loop 0 0\n')
            with self.assertRaises(RuntimeError):
                installer.validate_loopback_volume_plan(data_root, image, 1 << 30, fstab_path=fstab)

            # Verify atomic fstab append preserves prior lines cleanly.
            fstab.write_text('UUID=1234 / ext4 defaults 0 1')
            installer.append_fstab_entry(fstab, f'{image} {data_root} ext4 loop 0 0 # cpgit')
            lines = fstab.read_text().splitlines()
            self.assertEqual(
                lines,
                ['UUID=1234 / ext4 defaults 0 1', f'{image} {data_root} ext4 loop 0 0 # cpgit'],
            )

            # Verify traversable directory creation stays 0755 even under umask 0077.
            old_umask = os.umask(0o077)
            try:
                nested = root / 'new-parent/cpgit-mount'
                installer._mkdir_traversable(nested, 0o755)
                self.assertEqual((root / 'new-parent').stat().st_mode & 0o777, 0o755)
                self.assertEqual(nested.stat().st_mode & 0o777, 0o755)
            finally:
                os.umask(old_umask)

    def test_preflight_reports_multiple_errors_in_one_pass(self):
        parser = installer.build_parser()
        with tempfile.TemporaryDirectory(prefix='cpgit-plan-') as directory:
            root = Path(directory)
            args = parser.parse_args([
                '--plan',
                '--data-root',
                str(root / 'not-mounted'),
                '--domain',
                'invalid_host',
                '--admin-email',
                'not-an-email',
                '--ssh-port',
                '443',
                '--mail-config',
                str(root / 'missing-mail.toml'),
                '--binary',
                str(root / 'missing-binary'),
            ])
            with self.assertRaises(RuntimeError) as ctx:
                installer.preflight(args)
            message = str(ctx.exception)
            self.assertIn('Release binary not found', message)
            self.assertIn('Invalid DNS hostname', message)
            self.assertIn('Invalid --admin-email', message)
            self.assertIn('Invalid --ssh-port', message)
            self.assertIn('not a mounted dedicated filesystem', message)
            self.assertIn('SMTP config file not found', message)

    def test_dev_demo_smoke_test(self):
        candidates = [ROOT / 'target/debug/gitsvc', ROOT / 'target/release/gitsvc']
        binary = next((p for p in candidates if p.is_file()), None)
        if binary is None:
            self.skipTest('gitsvc binary not built yet')
        proc = subprocess.run(
            [
                sys.executable,
                str(ROOT / 'scripts/dev-demo.py'),
                '--binary',
                str(binary),
                '--http-port',
                '0',
                '--ssh-port',
                '0',
                '--smoke-test',
            ],
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn('PASS: local demo web console and loopback sign-in flow', proc.stdout)


if __name__ == '__main__':
    unittest.main()
