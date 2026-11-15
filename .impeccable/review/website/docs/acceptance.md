# Documentation and header acceptance, 15 November 2026

The user reported content scrolling above the header and requested a translucent
blurred header above content, Docs as the only text navigation link, a GitHub icon
button, and a full documentation section like ItsyKit's. This is a code-led
extension of the approved Familiar standard, with no new pixel comp or world.
The actual ItsyKit docs and its local implementation were inspected.

- Header: sticky top 0, z-index50, white alpha0.8, blur16px. After scrolling the
  home image and installation content, elementsFromPoint reports header above
  content. Header links are home brand, Docs and accessible GitHub SVG button.
- All15 public pages checked at390,768,1440px: one H1, no document overflow.
- Documentation: grouped240px sticky sidebar, page/chapter wayfinding, native
  mobile details closed/open; code blocks scroll locally and are keyboard-focusable.
- Native clipboard click copied the plan command and announced Copied.
- Current heading anchor top95.9px exceeds header bottom73.1px at1440px.
- Moving duplicated CSS to supported Prewind utilities preserves computed values:
  heading padding47.1392px and top border1px #dce2e9, article min-width0,
  sidebar overflow auto, nav list-style none, pre border1px #dce2e9.
- Local HTTP crawl: all15 pages,8 linked assets, internal anchor targets and
  /install -> /docs/install, /source -> /docs/development redirects pass.
  Private templates, config and data return404. Native ItsyKit validates15 pages.
- Full mise exec -- bash scripts/check passes32 Rust tests, native Git/OpenSSH,
  offline backup, web/SMTP, installer and real rootless byte/inode ENOSPC.
  Refreshed cargo audit finds no advisories in286 dependencies. No application
  source authored here beyond integrating reviewed essentials commit79f053a.
- Detector: zero primary findings,19 advisory color findings from standalone
  page fragments without layout CSS and unchanged starter selectors. Rendered
  colors match the incumbent palette. No new color/type/radius primitives.
- Original downloadable preview hash unchanged:
  00ae789316f9157b1c31f8435ebd494bd9f5b34d91950bc22ce3b8dd4475752b.
  Preview predates essentials; docs explicitly separate newer source features.
- Publication credential review scanned369 reachable source/history blobs for
  common credential/private-key patterns. Hits were only literal format markers
  used by backup validation and invalid-key tests; no credential payload found.
  No Git host access, source imports or client-remote changes in this task.

Captures in this directory cover installation desktop1440x1000, phone390x844
(closed/open navigation and code), scrolled header1280x900, backup opening and
restore1280x900, and getting started390x844. Every saved PNG was opened. Transitions
settled before captures. The mobile open/code captures precede only a wording
clarification of the preview note, outside those states' inspected content.
