# cpgit

A standalone Rust service for private Git repositories. OpenSSH authenticates
personal keys; a restricted Rust dispatcher authorizes each operation against the
service's own SQLite policy, then executes native Git. Rails is not involved.

The service provides local management, reader/writer/repository-admin roles,
separate service administration, archive/soft-delete/restore, an explicit
service-admin permanent purge, an audit log, storage admission checks, and portable
Git bundles. An optional standalone management GUI uses email one-time codes,
with a separate unprivileged Rust web process and daemon-owned authorization.
The essentials add offline full-instance recovery and read-only repository
browsing. There is no backup scheduler, deploy-key system, CI runner, branch
protection, web editing or LFS service.

Website: https://cpgit.codepilot.com · [Documentation](https://cpgit.codepilot.com/docs)
· [Public source](https://github.com/codepilotsf/cpgit). The downloadable 0.1.0
preview predates the essentials update; build the current source for those additions.

## Browser management

The GUI manages repositories, users, SSH keys, permissions, lifecycle, bundles,
audit and storage without CP Hub. It supports automatic HTTPS on ports 80/443
or a configured loopback HTTP port behind an existing HTTPS reverse proxy.
Regular users see their permitted repositories; repository and service admins
receive the corresponding management controls.

Build an installation archive with `bash scripts/package`. The fresh Linux/systemd
installer checks a dedicated data filesystem and creates four separate service
identities. It refuses existing installations; adding the GUI to an activated
service is a separately reviewed upgrade. Configure an existing SMTP relay and
enroll the administrator email, then sign in with an emailed code. See the
[browser installation and security guide](docs/web.md) for both modes, existing
identity enrollment, package contents and target acceptance checks.

The essentials GUI is deployed at https://git.codepilot.com with verified trusted
HTTPS, SMTP delivery, separate web-identity isolation and encrypted off-server
offline restoration. The complete authenticated public browser journey,
independent certificate renewal, public replacement-host boot/cutover and recurring
backup/retention setup remain unverified. This existing-service upgrade does not
establish fresh-host installer acceptance. See the [current deployment summary](https://cpgit.codepilot.com/docs#verified-deployment).

## Build and verify

Linux, Git, OpenSSH client/server, GnuPG, a C compiler, Python 3, and the pinned Rust
toolchain are required. SQLite 3.54.1 is bundled by the locked dependency tree.

The separate public product site lives in [website/](website/README.md). It uses
ItsyKit, a real GUI preview and a short installation guide. Its local preview
and package preparation commands do not deploy the site or publish a release.

```sh
mise install
mise exec -- cargo build --locked --release
mise exec -- bash scripts/check
mise exec -- cargo audit
```

`scripts/check` uses only disposable keys, repositories and tokens. It starts an
unprivileged SSH listener on loopback, then uses a private user/mount namespace for
real byte/inode exhaustion tests. It never changes the host's SSH configuration,
accounts, production repositories, or mounts. The rootless SSH fixture uses the
host account's existing shell and a fixed launcher; the production account must
use the supplied restricted-login entry point. See [verification](docs/verification.md)
for what is and is not covered.

## Management

Copy [the configuration template](config/gitsvc.example.toml), replace its example
values after inspecting the intended host, and follow [installation](docs/operations.md).
The template intentionally refuses production startup until distinct identities,
a volume marker, and a hard storage boundary have been configured.

The CLI calls the daemon's authenticated Unix-socket API. Use a private token file,
not a token in a URL or a command-line argument. `init` prints a bootstrap secret
once, when deliberately invoked by the operator. Do not commit that output.

```sh
gitsvc --config /etc/gitsvc/config.toml status --token-file /secure/operator-token
gitsvc api POST /v1/users --token-file /secure/operator-token \
  --json '{"display_name":"Example developer"}'
gitsvc api POST /v1/repositories --token-file /secure/operator-token \
  --idempotency-key example-create-1 --json '{"name":"Example project"}'
```

Creation and lifecycle calls return operation IDs. Poll `/v1/operations/ID` until
`completed` or `failed`. Repository/user changes require `--if-match VERSION`;
repository versions and HTTP ETags are returned by the API. Key input belongs in
a private JSON body file when convenient; no arbitrary `authorized_keys` options
are accepted. The complete local contract is in [API and CLI](docs/api.md).

Clone URLs use a stable, human-readable name:

```text
ssh://git@git.example.com/cpgit.git
git@git.example.com:cpgit.git
```

The second form is equivalent SSH shorthand. Creation/import accepts an optional
`clone_name`; otherwise the service derives one from the display name. Names stay
reserved through archive and delete. Explicitly changing a clone name retires
its previous named address; changing only the display name keeps the URL. Internal
storage still uses immutable UUIDs, and existing `/repos/UUID.git` URLs continue to work. Port 22 is omitted;
other configured ports remain explicit. The
[shared SSH configuration](docs/operations.md#shared-ssh-on-port-22) serves Git
and administration on port 22. The owner-authorized
[live upgrade](docs/deployments/2026-11-04-friendly-urls.md) verified the three
active named routes and retained the port-2222 listener for existing UUID URLs.

Archive preserves reads and blocks writes. Soft delete blocks all Git access while
retaining storage and the route. Restore returns to archived. Current keys,
memberships, emergency denies, and quotas continue to apply. These actions cannot
recover a lost disk or undo a force-push.

Offline full-instance backup and restore commands preserve policy, repositories,
configuration and explicitly inventoried host secrets. See the
[recovery runbook](docs/backup-recovery.md) for maintenance, encryption and
off-server recovery. Git bundles and soft-delete restore are not instance backups.

A separate service-admin `purge` action permanently removes repository bytes and
its repository-only export, staging, and consumed upload artifacts. It requires an
expected version, a stable idempotency key, and the exact current display name as
typed confirmation. It drains all sessions and jobs before deletion, never follows
symlinks, and keeps only the UUID/name/route tombstones plus audit and replay
records. A purged repository cannot be restored, exported, or reached over SSH;
its clone names remain reserved forever. See the [API contract](docs/api.md#permanent-purge).

## Status

The standalone implementation and disposable checks pass locally. A separate
loopback rehearsal on `git.codepilot.com` passed the real OS-account and resource
boundaries and a 406 MB active-source import/clone/export on 1 GiB RAM. The owner
then authorized public Git SSH at `git.codepilot.com:2222`, now externally verified
and enabled at boot. The owner's personal key is enrolled and signed external
SSH login is verified. The initial `cpgit` copy passed external clone/push/export
with the owner's repository-admin access. During early development, this project's
development home remains GitLab. Ongoing CP Git testing uses a separate
[Gestalt Haus test checkout](docs/deployments/2026-11-03-gestalt-haus-test.md)
with verified clone, push/pull and export.
The existing CP Git copy is retained as a verified snapshot without automatic
synchronization. See the [live repository record](docs/deployments/2026-11-03-cpgit-import.md),
[target report](docs/rehearsals/2026-11-03-droplet.md),
[activation record](docs/deployments/2026-11-03-public-activation.md) and
[personal access record](docs/deployments/2026-11-03-personal-key.md).

CodePilot Hub now displays the named URLs and lets its owner and current
repository admins edit repository names and clone names. Hub delegates to the
private management bridge; the service rechecks a repository admin's current
authority inside the mutation transaction. See the
[deployment record](docs/deployments/2026-11-04-friendly-urls.md) for live evidence.

The supplied [build plan](git-service-build-plan.md) is preserved unchanged.
[Findings](docs/findings.md), [security boundaries](docs/security.md), and
[operator runbooks](docs/operations.md) describe the implementation and its limits.

## License

cpgit is free and open source under the [MIT License](LICENSE). Third-party
components retain their own licenses and notices.

[Essentials security review](docs/essentials-review.md) records the integrated GUI
controls and acceptance boundaries. [Status and browsing](docs/status-and-browsing.md)
describes read-only files/README/commits and simple external health checks.
