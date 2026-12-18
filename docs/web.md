# Standalone browser management

The optional GUI is a separate Rust process using the same `gitsvc` executable.
It does not need CP Hub, Node, a JavaScript build service, another database, or a
public management API. The daemon remains the source of permission and lifecycle
truth. Browser access does not replace native Git/OpenSSH transport.

Service admins manage accounts, repositories, memberships, storage and audit.
Members land on a full-width repository list. Their account menu in the
upper right contains **My SSH keys** and **Sign out**. Repository admins
can track imports, exports and other work in **Settings** → **View repository
jobs**. Service admins can open **Status** → **View all jobs** for history
across repositories. Every request checks current permissions.

**Users** lists enabled accounts. **You** marks the current account. The
**Access** column shows the enrolled email address or, for accounts without
email sign-in, whether an SSH key or API token is available. Use **Show
disabled users** below the list to include disabled accounts. The selection
persists across pages and edits. Choose **Hide disabled users** to return to
the default list.

Select a name to edit an account, or **SSH keys** on its row to manage that
user's keys. Service admins can open **My SSH keys** beside **Sign out** in
the sidebar or mobile menu.

**New user** opens a separate form. **Send invitation email** is off by
default. If selected, the new user receives a private link valid once for
one hour. Open **Accept invitation**, check the email address, then choose
**Continue as [email]** to sign in without typing an address or code. If
another account is signed in, sign out and reopen the link. An expired link
or a browser without JavaScript can use the normal email code sign-in.
Creating a user grants no repository membership.
For an existing account, edit its email address instead of creating a duplicate.

The Users page reports whether the mail server accepted the invitation.
If delivery fails, the mail service is busy or the response times out, the
account still exists. The user can visit the sign-in page directly. Editing
an account or submitting a duplicate email sends no invitation.

The Repositories page defaults to **Active**, with explicit Archived and Deleted
filters and no All option. Provisioning/error remain internal operational states;
inspect their work in **Status** → **View all jobs**. Search and state apply to the
current bounded page. Named Zjax actions update only the results/summary, preserve
input focus, debounce typing by 200ms, and cancel/ignore stale responses. State
changes apply immediately. Filter values remain in the URL and pagination; native
GET submission works without JavaScript. Empty/invalid state queries normalize
to Active. Zjax is vendored in the binary, loaded only on Repositories, and uses
no inline handlers, unsafe-eval or external assets. Its upstream license is
included by the package notice collector. The published installer preview remains
unchanged until a new versioned artifact is separately authorized.

Repository creation has one toolbar action, **New repository**. Its **Import
from URL** path supports public/private HTTPS sources with a temporary token;
bundle upload remains under **Import a bundle** for advanced transfer/recovery.
See [URL import](url-import.md) for worker setup, limits and retries. The
current binary migrates the database to [schema 7](pull-requests.md).
The original public preview archive predates URL imports and pull requests.

The interface uses email one-time codes and administrator-created accounts. There
are no passwords, public signup or password reset flows. Configure an existing
SMTP relay; this package does not create an email-provider account.

## Guided installation

On a Linux systemd host with `curl` installed, run:

```sh
curl --proto '=https' --tlsv1.2 -fsSL https://raw.githubusercontent.com/codepilotsf/cpgit/main/scripts/bootstrap.sh | sh
```

The bootstrap offers to install missing OS packages on Debian and Ubuntu.
Use Debian 12+, Ubuntu 24.04+, or install the equivalent dependencies yourself
on another systemd distribution (including Python 3.11+). With permission,
the bootstrap installs the pinned Rust toolchain for the current user. It
builds from GitHub `main` in a temporary directory and runs the installer
below with `sudo`. Build as an ordinary user with `sudo` when available.
Review [the bootstrap source](../scripts/bootstrap.sh) before running it, or
use the archive route to build and inspect a specific revision.

## Fresh installation package

Build a local archive with `bash scripts/package` (works with `rustup`/`cargo`
on `PATH` or with `mise`). It includes the Rust binary, installer,
configuration templates, units and operator documentation. It does not publish
or deploy anything. Linux, systemd, Python 3.11+, native Git, OpenSSH, and
`e2fsprogs` (when creating a single-disk loopback volume) must already be
installed on the destination; inspect their installed versions and patch
status. Build on the target Linux architecture and a compatible libc.

Git data requires a dedicated local ext4 or XFS filesystem so repository writes
cannot fill `/`. The installer supports two ways to provide that boundary:

- **Existing mounted volume:** mount an empty ext4 or XFS block filesystem at
  `--data-root` (for example `/srv/cpgit`). The installer checks its mountpoint,
  distinct device from `/`, block-device source, empty contents, free bytes and
  capacity. It refuses ordinary directories, bind mounts, network filesystems,
  existing service accounts and existing installation files.
- **Single-disk server (opt-in loopback volume):** pass
  `--create-volume-size 20G` (or answer the prompt in interactive mode). During
  `--apply`, the installer allocates a **non-sparse** ext4 image (default
  `/var/lib/cpgit-data.ext4`, override with `--volume-image`), checks that host
  OS headroom remains free, formats it with `mkfs.ext4`, mounts it at
  `--data-root`, verifies the block-device mount and filesystem UUID, and adds
  an `/etc/fstab` entry so it remounts across reboots.

A project quota installation still uses the manual runbook and requires actual
quota and exhaustion verification. Neither a configured reservation nor a
volume marker proves that a project quota exists.

After unpacking the archive on a **fresh** host, run the guided interactive
installer:

```sh
sudo python3 install.py
```

Interactive mode checks TCP ports 80 and 443 before offering automatic HTTPS.
For a local listener it checks your chosen loopback port and suggests an
available port if the default is occupied. In this mode the operator provides
HTTPS before using browser sign-in. The installer prompts for your web hostname,
administrator email, Git SSH port, storage, and SMTP relay settings. It offers
a live SMTP TLS/login check without sending email and requires confirmation
after showing the full service installation plan.

For non-interactive installation, create a private SMTP TOML file using
`config/mail.example.toml`, mode `0600` (replacing all placeholder values).
Remote SMTP uses verified implicit TLS or required STARTTLS. A plaintext SMTP
sink is allowed only on a literal loopback address in explicit development mode.

Run a read-only preflight first (add `--check-smtp` to test live SMTP TLS and
authentication, and `--create-volume-size 20G` on a single-disk host):

```sh
sudo python3 install.py --plan --check-smtp \
  --data-root /srv/cpgit --domain git.example.com \
  --admin-email operator@example.com --mail-config /root/cpgit-mail.toml
```

Review the plan, then run `--apply` with `--acme-production` for trusted
production certificates (or omit `--acme-production` for staging / proxy mode):

```sh
sudo python3 install.py --apply --acme-production \
  --data-root /srv/cpgit --domain git.example.com \
  --admin-email operator@example.com --mail-config /root/cpgit-mail.toml
```

The installer verifies daemon readiness and confirms that `gitsvc.service`,
`gitsvc-ssh.service`, `gitsvc-web.service` and `gitsvc-fetch.socket` remain
active. Failure retains state for inspection; the installer does not remove
accounts or data or silently retry a partially installed host. The installer
does not download OS packages, partition raw disks, edit DNS, change
administrative SSH, import data or modify client remotes.

Git SSH uses a separate port, default `2222`; select an unused port with
`--ssh-port`. Administrative SSH stays as it is. The restricted Git account uses
the fixed root-owned login entry point and fixed trusted hooks. The initial
operator token is written privately to `DATA_ROOT/control/operator-token`, owned
by `gitctl`, mode `0600`; the installer never prints it. The administrator email
is bound to the bootstrap service identity in the initialization transaction.

### Automatic HTTPS

The default installation mode binds HTTPS on `443` and redirects HTTP GET/HEAD on
`80` to the fixed configured HTTPS origin. TLS-ALPN-01 validation uses `443`.
Point the chosen DNS name at this host and make both ports reachable. A TLS
terminating proxy in front of this mode can prevent validation; use proxy mode
instead. Occupied listeners cause startup/preflight failure, not takeover.

ACME defaults to staging so rehearsals do not request production certificates.
Staging certificates are not browser-trusted. For the real installation, pass
`--acme-production` deliberately (or confirm it in interactive mode); this
requests a trusted certificate and accepts the CA's terms for this installation.
If you installed with staging first and want to switch to production afterward,
set `acme_production = true` in `/etc/gitsvc/web.toml` and restart
`gitsvc-web.service` (`sudo systemctl restart gitsvc-web`). Certificate
acquisition and renewal run in the unprivileged web process; the cache is
private under `/var/lib/gitsvc-web/acme`. A certificate failure does not fall
back to HTTP login. The CA account key and certificates survive service
restarts and package upgrades. They are not included in Git exports or the
installation archive.

### Existing HTTPS reverse proxy

Use `--mode proxy --http-port 8080` with the same installation arguments. The web
process binds `127.0.0.1:8080`, and the public origin remains
`https://git.example.com`. Configure the existing proxy to terminate HTTPS,
preserve the original `Host`, and forward to that loopback listener. Forwarded
headers never change application origin, security policy or authorization. Give
this application its own host; production session cookies are host-scoped.

The web process rejects a Host that differs from the configured public origin.
POSTs also require an exact matching Origin and a CSRF token. Its upstream HTTP
connection may be local plaintext; the browser-facing origin must be HTTPS.
`public_origin` can include a nondefault HTTPS port when configuring proxy mode
manually. Plain HTTP browser sign-in is allowed only for explicit loopback
`development=true`; it is not a production access mode.

## Add the GUI to an existing service

This is an upgrade, not a fresh installation. Do not run the fresh installer or
rehearsal scripts against an activated service. Review the candidate and authorize
target work separately. Preserve existing user IDs, keys, memberships, repository
UUIDs, data, names, SSH listeners, Hub ownership and client remotes.

Schema 5 adds browser accounts, short-lived challenges/sessions, admission counters
and retained-upload metadata in an audited transaction. Existing users have no
email enrollment and cannot sign in until explicitly enrolled. Existing API tokens
and SSH keys retain their meaning. Older binaries refuse schema 5; rollback must
keep a schema-compatible binary. Never remove migration rows or replay an older
policy database to downgrade.

Create a separate `gitweb` user/group without Git data or lookup membership. Add
`gitweb` to the daemon's supplementary groups, configure `web_uid`, `web_gid` and
`web_mail_file`, and install the web unit and optional daemon mail drop-in. The
private mail file belongs to `gitctl`, mode `0600`. The headless daemon's default
unit remains restricted to AF_UNIX; the explicit mail drop-in admits IPv4/IPv6 for
SMTP. Inspect any existing unit limits and host-specific drop-ins before changing
them. The web unit denies the Git data tree through a separate mount namespace.
Its only persistent writable state is the private certificate cache.

The daemon creates `web.sock` mode `0660`, in the distinct web group, and checks
SO_PEERCRED against the configured web UID. That endpoint accepts OTP requests,
invitation previews and confirmations, opaque browser sessions and scoped management requests. It does not create
operator tokens or accept bridge impersonation. The existing management socket
stays mode `0600` and daemon-UID-only. A browser session credential is not an
operator API token and cannot authenticate to that socket.

Enroll an **existing** identity with its current user version:

```sh
gitsvc api GET /v1/users --token-file /secure/operator-token
gitsvc api PATCH /v1/users/USER_UUID --token-file /secure/operator-token \
  --if-match VERSION --json '{"email":"person@example.com"}'
```

Use the existing private token file, never a secret in argv. Email enrollment does
not create a new Git identity or transfer ownership from Hub. Local GUI changes
operate on the same service records as Hub; there is no second permission store
or automatic membership synchronization. If Hub later writes membership policy,
that current service policy applies immediately in the GUI too.

Email changes, disable/enable and other versioned user edits invalidate existing
browser sessions and pending codes. Existing Git keys are changed only by explicit
key operations or user enable/disable policy. Recovery uses the authenticated CLI
on the same existing identity; no password bypass, public bootstrap route or
silently recreated account is available.

## Authentication behavior

- Eight-digit cryptographically generated codes expire after ten minutes, allow
  five guesses and work once. Replacement codes invalidate earlier ones.
- Known accounts receive at most six code deliveries/hour, with thirty submitted
  guesses/hour per identity and a service-wide 300 request/hour bound. Account
  throttling and unknown/disabled addresses return the same generic response.
- Up to four workers send email outside the policy mutex. Invitations can use
  at most three, leaving capacity for sign-in codes. An undelivered code is
  unusable. If an invitation fails, the account stays active and the admin
  sees a notice. The browser never shows mail provider diagnostics. Check the
  private service logs and configuration if email does not arrive.
- Only hashes of challenge handles, codes and browser session secrets are stored.
  A code hash includes the browser's random secret handle, which is not retained
  in plaintext in the database. No code or session secret appears in URLs, audit,
  templates or service logs.
- New browser sessions last up to 30 days for members and administrators.
  Activity cannot extend that deadline. Existing sessions keep their original
  expiry, and sessions survive a normal daemon restart. Sign out on shared devices.
  Reauthentication rotates the credential and revokes the previous browser session.
  Each request rechecks the enabled user, current user version, emergency deny and
  current repository role. Sign-out revokes that session.
- Production cookies use `__Host-`, Secure, HttpOnly, SameSite=Lax and Path=/;
  there is no Domain attribute. Development cookie names include the origin's
  digest so separate loopback ports do not share the application cookie.
- Responses are not cached. CSP disallows framing, inline scripts, inline styles
  and third-party assets. The application does not load remote fonts or scripts.

## Imports, exports and operations

Import a self-contained bundle plus its cpgit manifest. For an ordinary source,
prepare supported branch/tag refs (`git bundle create repo.bundle --branches
--tags`), not extra bundle heads or unsupported namespaces. Browser manifests are
bounded to 512 KiB. The service's existing object, blob, ref, checksum, native
verification, filesystem and capacity limits still apply.

The browser uploads 256 KiB chunks; the daemon accepts at most 512 KiB per chunk.
It stores only daemon-owned opaque upload IDs. Chunks have exact offsets, replay
must match retained bytes, and the web process never receives a filesystem path.
In-progress uploads reserve their remaining bytes. After five minutes without
activity that admission lease ends; the bytes remain. A resumed upload reacquires
capacity before writing. A disconnected upload is listed under **Retained
uploads** for its initiating admin and can be resumed with the exact same files.
Uploaded bundles can be submitted for import without uploading them again.
There is no automatic deletion of abandoned input.

The existing durable import transaction consumes the upload and replaces its
browser resume metadata with the established import/upload records. Native jobs
publish a new immutable repository only after validation. A checksum or Git
validation failure remains a failed operation with retained artifacts.

Exports produce a bundle and a manifest. The GUI streams one bounded chunk at a
time, rechecking the browser session and repository policy for each daemon chunk.
Four download streams may run concurrently. Download both files and use the
manifest checksum when transporting/importing the artifact. Revocation can stop
future chunks; it cannot recall bytes already sent or a chunk already authorized.

Creation, lifecycle and export actions carry stable idempotency keys; versioned
forms carry their original expected version. A stale edit is rejected instead of
silently overwritten. The operation page distinguishes pending/running from
completed/failed and refreshes while work is pending. Key revocation reports
whether affected Git sessions have ended. Archive/delete retain bytes; restore
returns to archived. Permanent purge remains service-admin-only with the exact
current display name, expected version, stable idempotency and durable draining.
It is not offered as a storage-pressure remedy.

## Verification and target acceptance

`python3 tests/web.py` starts only disposable loopback HTTP, SMTP and daemon
fixtures. It covers actual emailed codes, cookies/Origin/CSRF, scoped visibility
and admin denial, stale edits, idempotent forms, personal key parsing/revocation,
interrupted/resumed uploads, native nonempty bundle import/export with ref/hash
parity, archive/delete/restore, reenrollment and disabled-user session invalidation.
Rust tests cover OTP replay, expiry, guess budgets, absent delivery, audit failure,
current roles, emergency deny, wrong peer UID and migration rollback. These run
under the test account; they are not separate-UID target evidence.

Before deploying: inspect the actual identities/groups and data boundary, verify
that `gitweb` cannot read policy/SMTP/data or call the operator socket, validate
effective systemd and OpenSSH settings, then separately verify public HTTPS,
certificate acquisition/renewal and cache persistence, real SMTP delivery and an
external browser sign-in. Rootless tests and a local advisory audit do not prove
those host/network boundaries. Existing activation records remain historical
SSH/Hub evidence, not acceptance of this new web candidate.

## Lightweight essentials

The existing console now includes [combined operational status and read-only
repository browsing](status-and-browsing.md) with shared branch-preserving
Code/Commits/Settings tabs, folder-first listings, safe same-repository and
HTTP(S) Markdown links, rendered/raw document views, line-numbered source,
linked commit history and collapsible per-file commit diffs. Offline [full-instance backup and recovery](backup-recovery.md)
remains a local operator workflow. The focused
[security review and account recovery path](essentials-review.md) describes the
controls, tests and deployment acceptance still needed.
