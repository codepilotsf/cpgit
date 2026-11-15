# Public cpgit website, 15 November 2026

## Authorization and scope

The owner explicitly requested deployment to `cpgit.codepilot.com`, then selected
**Publish the labeled preview** for the current Linux x86-64 installer download.
This authorizes this website and preview artifact, not an upgrade of the active
Git service, a change to source visibility or publication of future releases.

DNS already resolved to the existing ItsyKit host, `134.199.238.120`; no DNS
change was needed. The Git service remains on a different host and was not
contacted or changed. The ItsyKit server was already compatible, version 0.22.0
with socket activation and `GOMEMLIMIT=320MiB`; no installation, upgrade, service
policy change or new standalone web process was performed.

## Activated snapshot

- Public URL: https://cpgit.codepilot.com
- Deployed commit: `087ca49bf380d34d09cc55352d70b32482701c8f`.
- Release: `20261115-190937-ebf67e32fd2d05458c01de90`.
- Site: `cpgit-website-t3-server-gui-direction`.
- Source branch: `t3/server-gui-direction`, mapped in `website/itsy.config.json`.
- Target: existing `root@fleacms.com` installation; hostname registration is
  limited to `cpgit.codepilot.com`, with no WWW alias.
- Activation used native `itsy deploy`, its committed snapshot, target DNS check,
  deployment lock/journal, service activation and readiness checks. The existing
  socket unit remains active. Canonical URLs, robots and sitemap use the public
  HTTPS origin.

The installer preview is an immutable website asset in this snapshot:

```text
cpgit-0.1.0-linux-x86_64.tar.gz
4,733,287 bytes
SHA-256 00ae789316f9157b1c31f8435ebd494bd9f5b34d91950bc22ce3b8dd4475752b
```

It includes the cpgit MIT license and collected notices for 222 locked native
runtime/build dependencies. The collector preserves published notice files and
uses the explicit Apache-2.0 option for four dual-licensed crates whose published
archives omit their workspace license files. Local package builds remain outside
the website; do not replace these published bytes with a later local rebuild.
Future artifacts need a distinct version/filename and owner authorization.

## Verification

- `itsy status`: reachable; deployed code and content match the candidate commit.
- Public HTTPS GET `/`, `/install` and `/source`: 200 with correct canonical
  metadata and all local links/assets available. Production HTML has no dev reload
  script. Sitemap and robots point at the configured HTTPS origin.
- HTTP redirects with 308, preserving the installation path and query string.
- The public certificate passes standard hostname/trust verification, issued by
  Let's Encrypt YE2, expiring 13 February 2027 at 18:11:30 GMT. Renewal was not
  independently rehearsed.
- A full public download matches the recorded SHA-256 and checksum file. MIT and
  third-party notices are present inside it. Byte-range requests return 206 with
  the expected bytes.
- Private configuration, environment, layout and agent-guidance paths return 404.
- The public browser renders desktop and mobile layouts. Mobile has no document
  overflow after transitions settle; command blocks scroll locally. The install
  link and native clipboard command copying work. No external assets are loaded.
  Captures are under `.impeccable/review/website/live/`.
- Before/after routing snapshots confirm all 35 existing host routes, content,
  branch/commit metadata, indexing, redirects, TLS settings and download mappings
  are unchanged. Only this hostname/site and its TLS domain were added. All 36
  registered hostname readiness checks pass after activation. The service and
  socket are active; observed remaining available memory was about 549 MiB, with
  about 972 MiB of free swap. Existing memory policy was preserved.
- The first canonical check run failed the unchanged
  `sibling_failure_keeps_the_purge_fence` test: its final assertion observed
  `active` rather than `purged`. No Rust source or test was changed. The focused
  rerun passed, followed by a passing complete `mise exec -- bash scripts/check`,
  including native Git/SSH, browser/SMTP integration and byte/inode ENOSPC.
  Packaging and the new notice collector were also exercised directly.

## Remaining scope and recovery

The development repository still requires GitLab sign-in; its visibility and the
checkout's origin/upstream were preserved. The website discloses that restriction.
Preview labels remain because actual fresh-server installation, separate-UID
isolation, real SMTP and the installed Git service's HTTPS still need acceptance.
The website's own working certificate does not establish those boundaries.

Native activation retained its release/receipt and previous host configuration.
This is this site's first activation. Do not replace shared host configuration
to roll back one website or delete retained release bytes. Later site rollback
uses the site's own activation history. Taking this new site offline requires a
separately directed unregister operation.
