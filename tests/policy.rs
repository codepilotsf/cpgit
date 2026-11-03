use gitsvc::{config::Config, policy, ssh};

#[test]
fn ssh_command_grammar_has_no_shell_or_path_interpretation() {
    let id = "3dca28eb-003b-458a-a64b-fb0fc4e2fc3c";
    for route in [
        format!("repos/{id}.git"),
        format!("/repos/{id}.git"),
        format!("'repos/{id}.git'"),
        format!("'/repos/{id}.git'"),
    ] {
        for (cmd, write) in [("git-upload-pack", false), ("git-receive-pack", true)] {
            let parsed = ssh::parse_command(&format!("{cmd} {route}"))
                .unwrap()
                .unwrap();
            assert_eq!(parsed.repository_route, format!("repos/{id}"));
            assert_eq!(parsed.write, write);
        }
    }
    for route in ["cpgit.git", "/cpgit.git", "'cpgit.git'", "'/cpgit.git'"] {
        for cmd in ["git-upload-pack", "git-receive-pack"] {
            assert_eq!(
                ssh::parse_command(&format!("{cmd} {route}"))
                    .unwrap()
                    .unwrap()
                    .repository_route,
                "cpgit"
            );
        }
    }
    assert!(ssh::parse_command("").unwrap().is_none());
    for command in [
        "id",
        "sftp",
        "scp -t /tmp/x",
        "git-upload-archive repos/x.git",
        "git-upload-pack --help",
        "git-upload-pack /etc/passwd",
        "git-upload-pack repos/../etc.git",
        "git-upload-pack 'repos/x.git' ; id",
        "git-upload-pack $(id)",
        "git-upload-pack `id`",
        "git-upload-pack repos/x.git\nid",
        "git-upload-pack repos/x.git\0",
        "git-upload-pack \"repos/x.git\"",
        "git-upload-pack  repos/x.git",
        " git-upload-pack repos/x.git",
        "git-upload-pack /repos//x.git",
        "git-upload-pack ../cpgit.git",
        "git-upload-pack /cpgit.git/",
        "git-upload-pack /team/cpgit.git",
        "git-upload-pack /cpgit%2fgit.git",
        "git-upload-pack /CPGit.git",
        "git-upload-pack /-cpgit.git",
        "git-upload-pack /cpgit-.git",
        "git-upload-pack '/cpgit.git';id",
    ] {
        assert!(ssh::parse_command(command).is_err(), "{command:?}");
    }
    assert!(ssh::forced_identity(&format!("gitsvc-session {id}")).is_ok());
    for command in [
        format!("gitsvc-session {id}; id"),
        format!("gitsvc-session '{id}'"),
        "/bin/sh".into(),
        format!("gitsvc-session {id} x"),
    ] {
        assert!(ssh::forced_identity(&command).is_err());
    }
}

#[test]
fn keys_reject_options_private_material_certificates_and_multiline_input() {
    for text in [
        "command=\"id\" ssh-ed25519 AAAA",
        "-----BEGIN OPENSSH PRIVATE KEY-----",
        "ssh-ed25519-cert-v01@openssh.com AAAA",
        "ssh-ed25519 AAAA\nssh-ed25519 AAAA",
        "ssh-ed25519 @#$",
        "ssh-dss AAAA",
    ] {
        assert!(policy::parse_key(text).is_err(), "{text:?}");
    }
}

#[test]
fn refs_allow_force_and_delete_without_unsupported_namespaces() {
    let zero = "0".repeat(40);
    let old = "a".repeat(40);
    let new = "b".repeat(40);
    let updates = gitsvc::git::parse_updates(
        &format!("{old} {new} refs/heads/main\n{old} {zero} refs/tags/old\n"),
        "sha1",
        2,
    )
    .unwrap();
    assert_eq!(updates.len(), 2);
    for input in [
        format!("{old} {new} refs/merge-requests/1/head\n"),
        format!("{old} {new} refs/heads/main\n{old} {new} refs/heads/main\n"),
        format!("{old};id {new} refs/heads/main\n"),
    ] {
        assert!(gitsvc::git::parse_updates(&input, "sha1", 10).is_err());
    }
}

#[test]
fn storage_ids_and_symlinks_cannot_escape_the_service() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = Config {
        data_root: temp.path().to_owned(),
        ..Config::default()
    };
    assert!(cfg.repo("../../etc").is_err());
    std::os::unix::fs::symlink("/etc", temp.path().join("escape")).unwrap();
    assert!(gitsvc::git::allocated(temp.path()).is_err());
}

#[test]
fn rsa_parsing_and_fingerprints_do_not_require_private_key_cryptography() {
    let temp = tempfile::tempdir().unwrap();
    for bits in [2048, 3072] {
        let key = temp.path().join(format!("rsa-{bits}"));
        assert!(
            std::process::Command::new("ssh-keygen")
                .args(["-q", "-t", "rsa", "-b", &bits.to_string(), "-N", "", "-f"])
                .arg(&key)
                .status()
                .unwrap()
                .success()
        );
        let text = std::fs::read_to_string(key.with_extension("pub")).unwrap();
        let parsed = policy::parse_key(text.trim());
        if bits == 2048 {
            assert!(parsed.is_err());
        } else {
            let (canonical, fingerprint) = parsed.unwrap();
            let native = std::process::Command::new("ssh-keygen")
                .args(["-lf"])
                .arg(key.with_extension("pub"))
                .output()
                .unwrap();
            assert!(
                String::from_utf8(native.stdout)
                    .unwrap()
                    .contains(&fingerprint)
            );
            assert_eq!(
                policy::parse_key(&format!("{canonical} another comment"))
                    .unwrap()
                    .1,
                fingerprint
            );
        }
    }
}

#[test]
fn native_child_deadlines_are_enforced() {
    let mut command = std::process::Command::new("/usr/bin/sleep");
    command.arg("10");
    let started = std::time::Instant::now();
    assert!(gitsvc::git::capture(command, None, 1, 1024).is_err());
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
}

#[test]
fn supported_ref_validation_matches_native_git() {
    let mut names = vec![
        "refs/heads/main".to_owned(),
        "refs/tags/v1".into(),
        "refs/heads/a.b".into(),
        "refs/heads/a.locked".into(),
        "refs/heads/café".into(),
    ];
    for suffix in [
        "", "/", ".", "..", ".hidden", "a..b", "a.lock", "a/.lock", "a@{b", "a\\b", "a b", "a~b",
        "a^b", "a:b", "a?b", "a*b", "a[b", "a\u{7f}", "a\nb", "a//b", "a\"b", "a'b", "a]b", "a@b",
    ] {
        names.push(format!("refs/heads/{suffix}"));
    }
    for name in names {
        let native = std::process::Command::new("git")
            .args(["check-ref-format", &name])
            .output()
            .unwrap()
            .status
            .success();
        assert_eq!(gitsvc::git::valid_ref(&name), native, "{name:?}");
    }
}

#[test]
fn hook_installation_keeps_new_parent_directories_traversable() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let cfg = Config {
        hooks: temp.path().join("libexec/gitsvc/hooks"),
        executable: env!("CARGO_BIN_EXE_gitsvc").into(),
        development: true,
        ..Config::default()
    };
    gitsvc::ssh::install_hooks(&cfg).unwrap();
    for path in [
        &cfg.hooks,
        cfg.hooks.parent().unwrap(),
        cfg.hooks.parent().unwrap().parent().unwrap(),
    ] {
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
    gitsvc::ssh::verify_hooks(&cfg).unwrap();
}
