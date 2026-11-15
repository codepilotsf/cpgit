# Public documentation and GitHub publication, 15 November 2026

The owner requested a header above scrolling content, with translucent blur,
Docs as its only text navigation and a GitHub icon button. The owner also asked
for a full documentation section following ItsyKit's docs layout, supplied the
essentials feature handoff and authorized publication under codepilotsf on
GitHub. After the connected tools proved unable to create a repository, the
owner created the empty public codepilotsf/cpgit repository.

## Source and activated website

- Public source: https://github.com/codepilotsf/cpgit, main at implementation
  commit `8daa70b843c6d909e0a5bc1ac498fcf993638443` on initial publication.
- Reviewed essentials commit `79f053a` was integrated through merge `6bbb147`;
  the verification-document conflict preserved both branches' evidence.
- GitLab origin and upstream were preserved. No development changes were pushed
  to the retained CP Git service copy. Only the explicitly named GitHub main ref
  was pushed, with no checkpoint refs, history rewriting or release publication.
- Website: https://cpgit.codepilot.com/docs, deployment commit `8daa70b`.
- Native ItsyKit release: `20261115-193816-3f3c75a1e8588ce5465f7db8`.
- Existing website target: root@fleacms.com. No DNS, host policy, memory limits or
  software upgrade changed. The Git service host was not contacted; its separate
  service/SMTP/HTTPS deployment was being handled independently by the owner.

The new shared header uses sticky top 0, stacking level 50, white at 80% opacity
and 16px backdrop blur. The docs have grouped sticky navigation, current-page
chapters, a readable article column and native mobile disclosure. Fourteen guides
cover setup, configuration, users/keys, roles, lifecycle, browsing, bundles,
status/storage/audit, complete offline recovery, security, CLI, troubleshooting
and source builds. Old `/install` and `/source` URLs redirect to the corresponding
docs. The inherited palette, type and spacing remain unchanged. Required custom
CSS is limited to sidebar dimensions/viewport bounds, current/hover states,
heading anchor offsets and palette-based selection; layout/spacing/borders use
supported Prewind utilities.

## Verified evidence

- Full `mise exec -- bash scripts/check` passes 32 Rust tests, native OpenSSH/Git,
  offline backup, browser/SMTP, installer guards and actual rootless byte/inode
  ENOSPC. A refreshed `cargo audit` reports no vulnerabilities in 286 dependencies.
- Independent Impeccable review found no visual fixes. Its one persistence fix
  was resolved by the separate documenter; the reviewer scored it resolved with
  disposition ship. The shipped specialized role definitions are not exposed by
  this harness; fresh subagents used the global skill's degraded role contracts.
  Evidence is under `.impeccable/review/website/docs/`.
- All 15 public pages pass browser overflow checks at 390, 768 and 1440px. Native
  mobile disclosure, page chapters, heading offsets and actual command copying
  work. The live header stays above scrolled content at 390px with the intended
  computed stacking/opacity/blur. Desktop and mobile live captures were opened.
- Public HTTPS crawl validates all 15 pages,8 linked assets, internal anchors,
  canonical metadata and old-URL redirects. Sitemap includes all pages. Six
  private layout/configuration/data/guidance paths return 404. HTTP redirects 308
  to HTTPS with path and query preserved. Native `itsy status` validates source,
  remote code and content after activation.
- Anonymous GitHub raw reads of README, Cargo.lock and the public recovery guide
  match the committed bytes. Anonymous HTTPS Git ref inspection matches main.
  Credential-pattern review covered369 reachable source/history blobs; matches
  were literal private-key format markers in validation/invalid-input tests,
  without credential payloads. This is a scoped review, not proof that arbitrary
  source content is safe.
- Before/after fingerprints show only this site's commit, content and site-route
  values changed. All other 35 hostname routes, indexing, downloads, TLS policy,
  redirects and branch mappings are unchanged. Both shared service/socket remain
  active. Postdeploy available memory was 539,348 KiB with 996,008 KiB free swap.

The original preview was neither rebuilt nor replaced:
`cpgit-0.1.0-linux-x86_64.tar.gz`, 4,733,287 bytes,
SHA-256 `00ae789316f9157b1c31f8435ebd494bd9f5b34d91950bc22ce3b8dd4475752b`.
Full public download and Range 206 match. Its existing notices cover its own locked
build. New source dependencies do not retroactively change that artifact.

The docs explicitly separate this preview from newer essentials source features.
No fresh-host installer acceptance, real off-site recovery, or Git-host SMTP/TLS
acceptance is inferred from website publication. Future installer artifacts need
a distinct filename/version, notices and separate publication authorization.

## Subsequent service evidence update

The owner subsequently reported essentials `79f053a` live at git.codepilot.com
(release SHA-256
`2c9475e75f9825caa66167a12b7179700513a463ca882e529d45f823e5806014`).
The website overview, security, recovery, development and installation guides
were updated from that owner-supplied deployment handoff. This website task did
not contact or mutate the Git host or independently repeat its acceptance.

Reported verification now includes trusted HTTPS/security headers and cookies,
audited schema 4-to-5 preservation, distinct web UID isolation, unchanged SSH
policies, external native Git/ref/audit checks, SMTP accepted/delivered status,
and TLS cache persistence. A 1,722-entry production archive (2,615,604,983 bytes;
SHA-256 `dc91dd80a831423ed8b060eb7521122de0c4ae8ab91f220866cfb93d725128fd`)
was encrypted, transferred to Kirin and restored into a fresh network-isolated
offline tree with full native Git fsck and SQLite validation. This supersedes
loopback-only evidence, but not a public replacement boot/cutover, recurring
backups/retention, independent renewal, full authenticated public browser journey
or fresh-host installer acceptance. Those boundaries remain explicit. The
original installer archive and checksum remain unchanged.
