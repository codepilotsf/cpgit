# Gestalt Haus CP Git test project, 3 November 2026

The owner selected `sean-schertell/gestalt-haus` for ongoing CP Git testing while
keeping development of `cpgit` itself on GitLab. They then authorized resolving
Gestalt Haus's unpublished commits and bringing the copies up to date.

## Reconciliation

Kirin's original `/home/sean/Projects/gestalt-haus` checkout was seven commits ahead
of GitLab. They contained agent guidance and shared-skill updates, with no website
content or runtime changes. All shared files matched the pinned source and SHA-256
manifest. One imported README link required a consumer-level `.agents/README.md`;
that small fix was committed without changing the pinned shared files.

The seven commits and fix were published by normal fast-forward push. Another
skill sync arrived during verification. It was reviewed, checked against its newer
canonical revision and published too. Original Kirin and GitLab `main` now match
`db221dfd07c81a985923d8279a34d152eafed77c`, with clean working trees and no unpublished
main commits. Existing task branches/worktrees were preserved. No website deployment
or history rewrite was performed.

## Ready-to-use test checkout

Use this separate checkout on Kirin for CP Git tests:

```sh
cd /home/sean/Projects/gestalt-haus-cpgit-test
git pull --ff-only
git push
```

Its `origin` is:

```text
ssh://git@git.codepilot.com:2222/repos/a58fbd38-9fa8-442b-b9cf-162ef69bb1cb.git
```

The name is `Gestalt Haus test`, the default branch is `main`, and Sean's enrolled
personal key has repository-admin access. The existing operator membership was
preserved. The original Gestalt Haus checkout retains its GitLab origin and
upstream; `cpgit` also retains its GitLab origin. No automatic mirroring or website
deployment was configured.

The new test checkout stores the verified SSH host key and SSH settings in its
own Git metadata. Plain pull/push commands were checked without temporary
environment overrides. Neither the original checkout's SSH configuration nor
global SSH configuration was changed.

## Verification

A fresh read-only GitLab mirror supplied the import after the original seven
commits and documentation fix were published. Its 58,734,968-byte bundle contained
298 reachable objects, one branch and a largest blob of 8,280,623 bytes. Normal
limits were retained. The later concurrent skill update was delivered through a
normal fast-forward Git push to the same CP Git repository.

External personal-key clone, default branch, complete ref parity and native
full/strict integrity checks passed. A new verification commit was pushed to a
unique disposable branch, observed remotely and that branch removed. The usable
test checkout's main stayed clean, with no unpublished test commits. Ordinary
pull/push also passed. The subsequent main update and both disposable ref changes
have confirmed audit entries. The final self-contained export verified with the
latest main/default-branch metadata.

Original Kirin, GitLab, CP Git and the separate test checkout have matching main.
The [check report](2026-11-03-gestalt-haus-test.json) records the initial artifact,
final refs, reconciliation and audit evidence. The private host record is
`/etc/gitsvc/imports/gestalt-haus-test-2026-11-03.json`.
