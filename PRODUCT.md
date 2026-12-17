# cpgit

<!-- impeccable:product-schema 1 -->

## Platform

web

## Stack

Rust with the service's existing Axum dependency. Server-rendered HTML and CSS
with minimal JavaScript. The owner selected this instead of ItsyKit.

The separate public product website uses **ItsyKit**, with ordinary HTML/CSS,
layouts and minimal JavaScript. This supersedes the earlier plain static-file
choice for that site. The installed management service remains Rust/Axum.

## Users

Service administrators manage the installation. Regular users manage their own
SSH keys and see only repositories allowed by their current permissions.
Repository administrators manage their permitted repositories. Accounts are
created by administrators. New users can confirm a single-use invitation.
Regular sign-in uses one-time email codes. Sessions last up to 30 days for
all roles. Members access their repositories directly and manage personal
keys from the account menu. The administration sidebar is for service admins.

## Product Purpose

A small, self-contained package for hosting private Git repositories on a server
and managing them through a browser independently of CodePilot Hub.

## Positioning

A lightweight, no-frills alternative to larger self-hosted Git platforms. Native
Git and OpenSSH perform Git transport; the existing local policy service owns
permissions, lifecycle, storage safeguards and audit records.

## Operating Context

The GUI runs on the Git server. The owner selected automatic HTTPS on ports
80/443 when configured with a domain, plus a configurable HTTP listener for use
behind an existing reverse proxy. Email OTP requires configured email delivery.
Development happens locally; this request does not authorize deployment or
changes to the activated service, production identities, DNS, data or remotes.

## Capabilities and Constraints

- Repositories, users, personal SSH keys, reader/writer/admin memberships,
  lifecycle, import/export, audit/status/storage, offline instance recovery and
  bounded read-only browsing of files, rendered Markdown documents, line-numbered
  source, commit history and per-commit diffs.
- The console excludes pull request reviews, approvals, issues, CI, a registry,
  LFS service, deploy keys, web editing, backup scheduler or monitoring platform.
  The separate API and checkout CLI support pull requests and reviews.
- Preserve the authenticated private management boundary and current-policy
  checks. A browser session must not inherit unrestricted operator authority.
- Preserve immutable repository paths, fingerprint and route tombstones,
  version checks, idempotency, durable operations and actual-ref audit evidence.
- Archive and soft delete retain bytes. Restore returns to archived. The
  existing service-admin permanent purge remains an explicit, irreversible
  action with exact-name confirmation and the established safeguards.
- Preserve Hub integration and its ownership rules. Resolve account enrollment
  for existing service identities and membership authority before implementation
  that depends on them; never silently duplicate identities or transfer authority.
- The owner selected a separate unprivileged Rust web process, with a restricted
  private connection to the policy daemon. The web process must not hold an
  operator credential or access the policy database or repository files. Email
  transport configuration and HTTPS packaging are implemented locally and await
  separate target-host acceptance;
  no external email provider has been selected.

## Brand Commitments

The confirmed public product name is **cpgit**. A public product website should
promote the standalone tool and make installation instructions easy to follow.
The owner selected free and open-source distribution under the **MIT License**.
The owner subsequently authorized the website at cpgit.codepilot.com and its
labeled Linux x86-64 preview download. Public source access remains pending.
The public website should
emphasize simplicity and speed, with the Rust implementation stated clearly;
unmeasured performance comparisons or timing claims must not be invented.

Use Impeccable and real Mobbin references. Keep the interface lightweight and
focused on management. The owner selected the **Familiar standard** direction:
conventional developer-tool navigation, a neutral sidebar, white workspace,
readable repository tables and standard controls. Do not reopen the direction
or add decorative visual metaphors. The owner confirmed **GitHub and Gitea** as
the visual quality references. Their feature scope is not part of this product.

## Evidence on Hand

README.md, docs/security.md, docs/api.md, docs/verification.md and the unchanged
git-service-build-plan.md describe the existing implementation. Deployment
records describe the separately activated target. Mockup data must be labeled
as illustrative and must not imply current server inventory or measured health.

## Product Principles

- Make current access and repository state easy to inspect before acting.
- Report durable operation progress and verified completion honestly.
- Keep everyday work simple and consequential actions deliberate.
- Make the standalone installation useful without CP Hub.
