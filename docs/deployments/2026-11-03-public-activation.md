# Public Git SSH activation, 3 November 2026

Personal-key enrollment was subsequently authorized and verified; see the
[enrollment record](2026-11-03-personal-key.md). This activation record describes
the initial public-listener change.

After reviewing the rehearsal results, the owner explicitly requested enabling
port 2222 directly. The existing tested installation now accepts public IPv4
connections at `git.codepilot.com:2222` (`64.23.175.187`). No application code or
binary was changed during activation.

The dedicated `/etc/gitsvc/sshd_config` changed only `ListenAddress 127.0.0.1` to
`ListenAddress 0.0.0.0`. Native `sshd -t` and effective-configuration checks passed
before replacement. Only the dedicated Git listener was restarted. Both
`gitsvc.service` and `gitsvc-ssh.service` are enabled at boot. The existing 1 GiB
profile, shared 640 MiB cgroup ceiling and bounded 20 GiB data filesystem remain.

Administrative SSH on port 22 still works, and its configuration checksum did not
change. The dedicated listener permits only `git`, public-key authentication and
the restricted login chain. Password/keyboard-interactive authentication, root
login, PTY and forwarding remain disabled. Management remains on its authenticated,
filesystem-protected Unix socket with no TCP listener. UFW was inactive; activation
did not change firewall policy, DNS or client remotes.

## Verification

- The public SSH handshake succeeded from the development host outside the droplet.
- Its Ed25519 host key matched the public key retrieved through trusted operator
  SSH: `SHA256:C2f3kxwmA813mCFBPjugOwEqNcQr0f/CUO48wxRJuWs`.
- Connections as `git` and `root` without an enrolled key were rejected with
  public-key authentication required.
- Service readiness remained healthy, both units were active/enabled, and the
  original host key and fully allocated backing image were preserved.

The [external check report](2026-11-03-public-activation.json) records these results.
The earlier [rehearsal](../rehearsals/2026-11-03-droplet.md) covers native Git
clone/push, separate OS identities, failure recovery and the approved source round
trip. An authenticated external clone/push awaits personal-key enrollment and a
deliberately provisioned repository; it is not claimed by this activation check.

## Persistent state and rollback

The root-only activation intent/result is `/etc/gitsvc/public-activation.json`.
The original listener config is retained at
`/etc/gitsvc/sshd_config.before-public-2222`. The prior rehearsal installation
record now has phase `public-active`, which prevents the rehearsal installer from
refreshing this live target. The disposable deployment tests also reject its
public configuration. Do not run those tools on this service.

To withdraw public access if needed, restore the saved loopback config, validate
with `sshd -t -f /etc/gitsvc/sshd_config`, and restart only `gitsvc-ssh.service`.
Keep administrative SSH, policy, repository bytes and host identity intact. If
automatic startup must also be withdrawn, explicitly disable the two Git units;
activation enabled them whereas the rehearsal had left them disabled. Record any
rollback in the root-owned deployment state rather than rerunning the installer.

Permanent personal SSH keys have not yet been selected or enrolled. All disposable
test keys remain revoked and test users disabled. The private operator credential
stays on the droplet in its existing owner-only file. Production repository
migration and client-remote changes still require their own direction. The owner
excluded `codepilot/zia-mapper`; that exclusion continues to apply.
