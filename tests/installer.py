#!/usr/bin/env python3
"""Read-only installer guards; never creates host accounts, units or mounts."""
import importlib.util
import os
from pathlib import Path
import tempfile
import unittest

ROOT=Path(__file__).resolve().parents[1]
spec=importlib.util.spec_from_file_location('cpgit_installer',ROOT/'scripts/install.py')
installer=importlib.util.module_from_spec(spec);spec.loader.exec_module(installer)


spec=importlib.util.spec_from_file_location('rehearsal',ROOT/'scripts/install-rehearsal.py')
rehearsal=importlib.util.module_from_spec(spec);spec.loader.exec_module(rehearsal)


class InstallationGuards(unittest.TestCase):
    def test_existing_file_and_symlink_are_preserved(self):
        with tempfile.TemporaryDirectory(prefix='cpgit-install-') as directory:
            root=Path(directory);target=root/'private'
            installer.write(target,'retained',0o600,os.getuid(),os.getgid())
            with self.assertRaises(FileExistsError):installer.write(target,'overwrite',0o600,os.getuid(),os.getgid())
            self.assertEqual(target.read_text(),'retained')
            link=root/'alias';link.symlink_to(target)
            with self.assertRaises(RuntimeError):installer.write(link,'overwrite',0o600,os.getuid(),os.getgid())
            self.assertEqual(target.read_text(),'retained')
            self.assertEqual(target.stat().st_mode&0o777,0o600)
    def test_paths_reject_symlinked_ancestors_and_traversal(self):
        with tempfile.TemporaryDirectory(prefix='cpgit-install-') as directory:
            root=Path(directory);(root/'real').mkdir();(root/'alias').symlink_to(root/'real')
            with self.assertRaises(RuntimeError):installer.real_ancestors(root/'alias/child')
            with self.assertRaises(RuntimeError):installer.real_ancestors(root/'real/../child')
            with self.assertRaises(RuntimeError):installer.real_ancestors(Path('relative/path'))
    def test_no_follow_directory_writes_and_rehearsal_refresh(self):
        with tempfile.TemporaryDirectory(prefix='cpgit-install-') as directory:
            root=Path(directory);outside=root/'outside';outside.mkdir(mode=0o700)
            control=root/'control';control.symlink_to(outside)
            for script in (installer,rehearsal):
                with self.assertRaises(RuntimeError):
                    script.write(control/'token','secret',0o600,os.getuid(),os.getgid())
                with self.assertRaises((RuntimeError,OSError)):
                    script.ensure_real_dir(root,'control',0o755,os.getuid(),os.getgid())
            self.assertFalse((outside/'token').exists())
            self.assertEqual(outside.stat().st_mode&0o777,0o700)
            control.unlink()
            for value in ('initial','refresh'):
                rehearsal.write(control/'token',value,0o600,os.getuid(),os.getgid())
                self.assertEqual((control/'token').read_text(),value)
                self.assertEqual((control/'token').stat().st_mode&0o777,0o600)

    def test_package_has_separate_web_and_daemon_permissions(self):
        # Verify the actual packaged boundaries without mutating this host.
        unit=(ROOT/'packaging/systemd/gitsvc-web.service').read_text()
        self.assertIn('User=gitweb',unit);self.assertIn('InaccessiblePaths=/var/lib/gitsvc',unit)
        self.assertNotIn('SupplementaryGroups=gitdata',unit)
        daemon=(ROOT/'packaging/systemd/gitsvc.service').read_text()
        self.assertIn('RestrictAddressFamilies=AF_UNIX\n',daemon)
        web_mail=(ROOT/'packaging/systemd/gitsvc-web-mail.conf').read_text()
        self.assertIn('SupplementaryGroups=gitweb',web_mail)
        self.assertIn('RestrictAddressFamilies=\n',web_mail)


if __name__=='__main__':unittest.main()
