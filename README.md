# <img src="website/site/images/cpgit.svg" width="32" height="32" align="middle" alt=""> cpgit

A small, self-hosted Rust Git server for private repositories. OpenSSH handles
key authentication, native Git handles transfers, SQLite stores permissions and
audit logs, and an optional server-rendered web console manages repositories,
users, SSH keys, imports, and storage. No Node build step, no external database
server, and no password database.

![cpgit management console](website/site/images/management-console.png)

## What cpgit includes (and leaves out)

**Included**

- **Private Git over SSH:** personal Ed25519 or RSA (>= 3072-bit) keys, strict
  forced-command dispatch, and stable human-readable clone URLs.
- **Browser management console:** email one-time code sign-in (no passwords),
  repository creation, [read-only browsing](docs/status-and-browsing.md) with
  rendered READMEs, file previews, commit history and per-file diffs, user/key
  management, and operational Status/Storage views.
- **Simple per-repository roles:** Reader, Writer, and Repository Admin, plus
  Service Admin for server-wide settings and quotas.
- **Import and export:** import public or private repositories over HTTPS, or
  move branches and tags with checksummed Git bundles.
- **Safe lifecycle and backups:** archive (read-only), soft delete (blocks
  access while retaining data), restore to archived, explicit service-admin
  permanent purge with exact-name confirmation, append-only audit log, and
  offline full-instance backup/restore.
- **Pull requests via API and CLI:** review proposals, comments, decisions, and
  explicit fast-forward merges through the management API and the
  [`cpgit-pr`](docs/agent.md) checkout CLI.

**Intentionally left out**

- CI/CD runners, issue tracking, container/package registries, Git LFS server,
  deploy keys, web code editing, password auth, and branch protection rules.
  Direct pushes obey repository permissions; PR reviews do not block direct
  pushes.

---

## Try it locally (2 minutes)

Try the full web console and loopback Git SSH on a Linux machine without root,
systemd, a dedicated disk volume, DNS, or an SMTP server.

**Requirements:** Linux, Rust 1.99.1 (via [rustup](https://rustup.rs) or
[mise](https://mise.jdx.dev)), a C compiler, Git, and Python 3.11+ (plus
`openssh-server` if you also want to test local `git clone`/`git push`).

```sh
git clone https://github.com/codepilotsf/cpgit.git
cd cpgit
cargo build --release --locked   # or: mise install && mise exec -- cargo build --release --locked
python3 scripts/dev-demo.py
```

Open `http://127.0.0.1:8080` and sign in with `admin@example.test`. The 8-digit
sign-in code prints directly in your terminal. Everything runs in a temporary
directory on `127.0.0.1` and cleans up when you press `Ctrl+C`.

> **Local evaluation only:** `scripts/dev-demo.py` uses development mode over
> loopback HTTP. Never expose it to a network or use it for real repositories.

---

## Install on a Linux server

On a Debian 12+ or Ubuntu 24.04+ server with `curl` installed, open a terminal
as a user with `sudo` and run the command below.

```sh
curl -fsSL https://codepilot.com/cpgit | sh
```

The [bootstrap script](scripts/bootstrap.sh) checks for Git, OpenSSH, Python,
build tools, and the pinned Rust toolchain. It asks before installing any
missing packages or Rust, builds the current source, and launches guided setup.
You can also build an archive separately using the instructions below.

- **Let cpgit handle HTTPS:** If TCP ports 80 and 443 are free, the installer
  offers to serve cpgit at `https://git.example.com` with built-in Let's Encrypt
  HTTPS. Point your hostname at the server and make both ports reachable.
- **Use a custom local port:** Choose a free port, such as `8080`. The installer
  starts cpgit on `127.0.0.1`. Set up HTTPS separately to enable browser sign-in.

Have your SMTP relay details ready for email sign-in. The wizard also sets up
dedicated Git storage and a separate Git SSH port (default `2222`). It shows
the service installation plan before applying and refuses existing cpgit
installations.

### Build and install from an archive

An archive lets you build on one machine and install on another, or keep a
copy of the exact version you installed. The destination needs:

- A fresh Linux server with `systemd`, `git`, `openssh-server`, `e2fsprogs`
  (needed only for single-disk loopback volumes), and Python 3.11+:
  ```sh
  sudo apt update && sudo apt install -y git openssh-server e2fsprogs
  ```
- A DNS hostname pointing to the server and ports 80 and 443 reachable for
  automatic Let's Encrypt HTTPS. With a custom local port, you provide HTTPS.
- An SMTP relay for emailed sign-in codes (required STARTTLS on port 587 or
  verified implicit TLS on port 465).
- Dedicated Git storage so repository writes cannot fill `/`:
  - Either an already-mounted, empty **ext4 or XFS** block volume (for example
    at `/srv/cpgit`), **or**
  - Free space on a single-disk server so `install.py` can allocate a fixed-size
    non-sparse ext4 loopback image and persist it in `/etc/fstab`.

> **Prebuilt binaries:** Prebuilt packages for the current source are not yet
> published as a GitHub Release. The older 0.1.0 preview archive on
> [cpgit.codepilot.com](https://cpgit.codepilot.com) predates backups, Status,
> browsing, URL imports, and pull requests. Build the archive below on a Linux
> machine matching your server's CPU architecture and compatible libc.

#### 1. Build and unpack the installation archive

On a Linux build machine (works with `rustup` or `mise`; SQLite 3.54.1 is
bundled):

```sh
git clone https://github.com/codepilotsf/cpgit.git
cd cpgit
bash scripts/package
```

Copy the resulting `.local/packages/cpgit-*.tar.gz` archive to your server and
unpack it:

```sh
mkdir cpgit
tar -xzf cpgit-*.tar.gz -C cpgit
cd cpgit
```

#### 2. Run the guided installer

```sh
sudo python3 install.py
```

### Or install non-interactively

First create a private SMTP configuration file (mode `0600`):

```sh
sudo install -m 600 config/mail.example.toml /root/cpgit-mail.toml
sudoedit /root/cpgit-mail.toml
```

Run a read-only preflight check (`--plan`) and verify SMTP credentials
(`--check-smtp`). On a single-disk server, pass `--create-volume-size 20G` to
have `--apply` allocate a fixed 20 GiB ext4 loopback image at
`/var/lib/cpgit-data.ext4`, mount it at `/srv/cpgit`, and add an `/etc/fstab`
entry (omit `--create-volume-size` if `/srv/cpgit` is already a mounted
ext4/XFS block volume):

```sh
sudo python3 install.py --plan --check-smtp \
  --data-root /srv/cpgit --create-volume-size 20G \
  --domain git.example.com \
  --admin-email you@example.com \
  --mail-config /root/cpgit-mail.toml
```

Once the plan passes and DNS/ports are ready, install with `--apply` and
`--acme-production` (requesting a browser-trusted Let's Encrypt certificate and
accepting its terms; omitting `--acme-production` uses untrusted staging
certificates):

```sh
sudo python3 install.py --apply --acme-production \
  --data-root /srv/cpgit --create-volume-size 20G \
  --domain git.example.com \
  --admin-email you@example.com \
  --mail-config /root/cpgit-mail.toml
```

For a **custom local port**, add `--mode proxy --http-port 8080` and omit
`--acme-production`. See [docs/web.md](docs/web.md) for all installer options,
manual upgrades, and target acceptance checks.

---

## First 5 minutes after install

1. **Sign in to the console:** open `https://git.example.com`, enter your
   administrator email, and enter the 8-digit code sent over SMTP. If a code
   does not arrive, check `sudo journalctl -u gitsvc -n 30`.
2. **Add your SSH public key:** open **My SSH keys** beside **Sign out** in the
   sidebar (or navigation menu on small screens) and add your personal Ed25519
   or RSA (>= 3072-bit) public key.
3. **Create or import a repository:** click **New repository** to create an
   empty repository, or choose **Import from URL** to copy branches, tags, and
   history from any public or private HTTPS Git host.
4. **Clone and push over SSH:** copy the SSH URL from the repository panel.
   Fresh installations listen for Git SSH on **port 2222** by default so your
   host's administrative SSH stays untouched:
   ```sh
   git clone ssh://git@git.example.com:2222/my-project.git
   ```
   To use short `git@git.example.com:my-project.git` URLs with port 2222, add a
   block to your local `~/.ssh/config`:
   ```sshconfig
   Host git.example.com
     User git
     Port 2222
   ```
   To serve Git and administration together on port 22, see
   [shared SSH on port 22](docs/operations.md#shared-ssh-on-port-22).
5. **Manage users** from **Users**. For someone who already has an SSH key,
   open their existing user and add their email. Select **Service administrator**
   to grant access to all repositories and management of all users and admins.
   To invite a new person, go to **Users** → **New user**. Enter a name and email
   address. Select **Send invitation email** for a private, single-use link
   that expires in one hour. The recipient selects **Continue as [email]**
   to sign in. Assign **Reader**, **Writer**, or **Repository admin** roles
   on each repository separately.

Members land on **Repositories**. Open the account menu in the upper right
for **My SSH keys** and **Sign out**. Browser sessions last up to 30 days
for everyone, including service administrators. Sign out on shared devices.

---

## Day-2 operations, CLI, and security

### Clone URLs and lifecycle

Creation and import derive a stable lowercase `clone_name` from the display name
(or use one you supply). Display-name edits keep the clone URL; changing
`clone_name` retires the previous named route while preserving immutable
`/repos/UUID.git` access.

- **Archive** preserves reads and blocks writes.
- **Soft delete** blocks all Git access while retaining storage and reserved
  names. **Restore** returns a repository to archived under current permissions.
- **Permanent purge** is a separate, explicit service-admin action requiring
  the expected version, a stable idempotency key, and the exact current display
  name. It drains sessions and removes repository bytes while keeping UUID,
  clone-name, and audit tombstones. See [docs/api.md](docs/api.md#permanent-purge).

### Local CLI and management API

The daemon exposes an authenticated Unix-socket API (never bound publicly). The
fresh installer saves the bootstrap operator token privately at
`DATA_ROOT/control/operator-token` (owned by `gitctl`, mode `0600`):

```sh
sudo runuser -u gitctl -- gitsvc status \
  --token-file /srv/cpgit/control/operator-token

sudo runuser -u gitctl -- gitsvc api POST /v1/users \
  --token-file /srv/cpgit/control/operator-token \
  --json '{"display_name":"Example developer","email":"dev@example.com"}'

sudo runuser -u gitctl -- gitsvc api POST /v1/repositories \
  --token-file /srv/cpgit/control/operator-token \
  --idempotency-key example-create-1 --json '{"name":"Example project"}'
```

Mutating calls require `--if-match VERSION` and/or `--idempotency-key`. See the
complete contract in [docs/api.md](docs/api.md).

### Pull requests from a checkout

Copy [`scripts/cpgit-pr`](scripts/cpgit-pr) onto your `PATH` to compare
branches, open pull requests, list/view reviews, and comment using your
enrolled SSH key. Set `CPGIT_HOST` to your server's hostname:

```sh
export CPGIT_HOST=git.example.com
cpgit-pr compare
```

See [docs/agent.md](docs/agent.md) and [docs/pull-requests.md](docs/pull-requests.md).

### Backups and upgrades

Archive/soft-delete restore and Git bundles are not instance backups. Use the
offline `gitsvc backup create|verify|restore` commands documented in
[docs/backup-recovery.md](docs/backup-recovery.md).

The current source uses **schema 7**. Before upgrading an existing
installation, read [docs/pull-requests.md](docs/pull-requests.md#operator-sequence),
[docs/url-import.md](docs/url-import.md#fresh-installation-and-existing-service-upgrade),
and [docs/backup-recovery.md](docs/backup-recovery.md), and keep the matching
binary for older backups.

### Documentation map

| Guide | Covers |
| --- | --- |
| [docs/web.md](docs/web.md) | Fresh installation, HTTPS/proxy modes, SMTP auth, adding the GUI to an existing host |
| [docs/operations.md](docs/operations.md) | Manual headless install, shared SSH on port 22, quotas, offline recovery, upgrades |
| [docs/security.md](docs/security.md) | Process/UID isolation, SSH restrictions, revocation semantics, storage limits |
| [docs/api.md](docs/api.md) | Unix-socket HTTP API and CLI reference |
| [docs/url-import.md](docs/url-import.md) | Isolated HTTPS repository imports and worker setup |
| [docs/pull-requests.md](docs/pull-requests.md) | Pull request roles, fast-forward merges, schema 7 upgrade steps |
| [docs/agent.md](docs/agent.md) | `cpgit-pr` checkout CLI and SSH contract |
| [docs/status-and-browsing.md](docs/status-and-browsing.md) | Health monitoring scripts and read-only browsing limits |
| [docs/backup-recovery.md](docs/backup-recovery.md) | Offline full-instance backup, encryption, and disaster recovery |
| [docs/verification.md](docs/verification.md) | Test coverage and target-host acceptance boundaries |

---

## Development and contributing

**[GitHub](https://github.com/codepilotsf/cpgit)** is the home of cpgit. Start a
branch from `main`, add tests for behavior you change, and run the full check
suite before opening a pull request:

```sh
mise install                             # or use rustup (reads rust-toolchain.toml)
mise exec -- bash scripts/check
mise exec -- cargo audit                 # install cargo-audit separately when checking deps
```

`scripts/check` runs formatting, Clippy, Rust tests, native Git/OpenSSH
integration, pull requests, backup/restore, browser/SMTP, HTTPS URL import,
installer/demo guards, and rootless byte/inode exhaustion tests using only
disposable keys, repositories, and tokens. It never alters host SSH config,
accounts, or production data. *(Note: the final `unshare -Urmpf` storage test
requires a Linux environment that allows unprivileged user namespaces; see
[docs/verification.md](docs/verification.md).)*

Use disposable repositories, credentials, and identities. Keep production
settings, logs, and recovery material out of issues and pull requests.

The separate public product website lives in [website/](website/README.md). The
original [build plan](git-service-build-plan.md) is preserved unchanged alongside
[findings](docs/findings.md) and the [essentials security review](docs/essentials-review.md).

## License

cpgit is free and open source under the [MIT License](LICENSE). Third-party
components retain their own licenses and notices.
