# Standalone browser management

The optional GUI is a separate Rust process using the same `gitsvc` executable.
It does not need CP Hub, Node, a JavaScript build service, another database, or a
public management API. The daemon remains the source of permission and lifecycle
truth. Browser access does not replace native Git/OpenSSH transport.

Service admins manage users, email enrollment, repositories, memberships, storage
and audit. Regular users see permitted repositories and manage their own personal
SSH keys. Current repository admins manage those repositories. Every browser
request checks current policy; navigation visibility is not authorization.

The Repositories page defaults to **Active**, with explicit Archived and Deleted
filters and no All option. Provisioning/error remain internal operational states;
inspect their work in Status/Operations. Search and state apply to the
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
current binary migrates the database to [schema 8](pull-requests.md).
The original public preview archive predates URL imports and pull requests.

The interface uses email one-time codes and administrator-created accounts. There
are no passwords, public signup or password reset flows. Configure an existing
SMTP relay; this package does not create an email-provider account.

## Fresh installation package

Build a local archive with `bash scripts/package`. It includes the Rust binary,
installer, configuration templates, units and operator documentation. It does not
publish or deploy anything. Linux, systemd, Python 3.11+, native Git and OpenSSH
must already be installed on the destination; inspect their installed versions and
patch status. Build on the target Linux architecture and a compatible libc.

Prepare a dedicated mounted ext4 or XFS block volume for Git data. The installer
checks its actual mountpoint, distinct device from `/`, block-device source, empty
contents, free bytes and capacity. It refuses ordinary directories, bind mounts,
network filesystems, existing service accounts and existing installation files.
The dedicated filesystem is the supported automatic-install boundary. A project
quota installation still uses the manual runbook and requires actual quota and
exhaustion verification. Neither a configured reservation nor a volume marker
proves that a project quota exists.

Create a private SMTP TOML file using `config/mail.example.toml`, mode `0600`.
Remote SMTP uses verified implicit TLS or required STARTTLS. A plaintext SMTP sink
is allowed only on a literal loopback address in explicit development mode.

After unpacking the archive on a **fresh** host:

```sh
sudo python3 install.py --plan \
  --data-root /srv/cpgit --domain git.example.com \
  --admin-email operator@example.com --mail-config /root/cpgit-mail.toml
```

The default is a read-only preflight. Review it, then use the same arguments with
`--apply` to install files, five distinct OS accounts and systemd units and start
the installation. Failure retains state for inspection; the installer does not
remove accounts or data or silently retry a partially installed host. The
installer does not download dependencies, partition disks, mount volumes, edit
DNS, change administrative SSH, import data or modify client remotes.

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
`--acme-production` deliberately; this requests a trusted certificate and accepts
the CA's terms for this installation. Certificate acquisition and renewal run in
the unprivileged web process; the cache is private under
`/var/lib/gitsvc-web/acme`. A certificate failure does not fall back to HTTP login.
The CA account key and certificates survive service restarts and package upgrades.
They are not included in Git exports or the installation archive.

### Existing HTTPS reverse proxy

Use `--mode proxy --http-port 8080` with the same installation arguments. The web
process binds `127.0.0.1:8080`, and the public origin remains
`https://git.example.com`. Configure the existing proxy to terminate HTTPS,
preserve the original `Host`, and forward to that loopback listener. Forwarded
headers never change application origin, security policy or authorization. Give
this application its own host. Production session cookies are host-scoped.

Before exposing proxy mode, buffer request bodies with a size and time limit,
limit concurrent connections by source, and throttle POSTs to `/login` and
`/login/verify` by the actual visitor IP at the proxy. Start with three code
requests per address per hour and allow five verification attempts per request.
Adjust for shared networks. Test the limits from separate sources before
launch. CP Git sees a loopback peer here and ignores forwarded IP headers.
The browser nonce limit below supplements this control. A new browser can
obtain another nonce.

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
opaque browser sessions and scoped management requests. It does not create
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
  five guesses and work once. Requesting a code in another browser leaves an
  existing challenge usable. A successful login invalidates all pending codes.
- Known accounts receive at most six codes per UTC hour. Each code has its
  own five attempts, including across the hour boundary. No other browser's
  challenge can spend them. The service accepts up to 300 requests/hour. Account
  throttling and unknown/disabled addresses return the same generic response.
- Built-in HTTPS limits a peer IP to 30 code requests per hour and three
  for the same email address per hour. Proxy mode uses the browser nonce
  for these additional counters.
  The service checks them before charging the account or service. Verification
  of an expired, exhausted or undelivered challenge spends no further guesses.
- SMTP runs outside the policy mutex, with four delivery workers. A busy mail
  pool returns HTTP 429 before account lookup or challenge issuance. Delivery
  failure leaves the code unusable and does not expose provider diagnostics to
  the browser. Inspect private service logs/configuration if codes do not arrive.
- Only hashes of challenge handles, codes and browser session secrets are stored.
  A code hash includes the browser's random secret handle, which is not retained
  in plaintext in the database. No code or session secret appears in URLs, audit,
  templates or service logs.
- Browser sessions last at most twelve hours and survive a normal daemon restart.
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
repository browsing](status-and-browsing.md). Offline [full-instance backup and
recovery](backup-recovery.md) remains a local operator workflow. The focused
[security review and account recovery path](essentials-review.md) describes the
controls, tests and deployment acceptance still needed.
