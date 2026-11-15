# Behavior and evidence

- ItsyKit 0.22.0 validates all three pages, layouts and content with `itsy status`.
- Actual local HTTP responses compile metadata and partials. Every local page link
  and asset returned 200; private config, layouts, environment and guidance paths
  returned 404. The download checksum matches its bytes, with the approved MIT
  license in the archive.
- Native browser: mobile navigation opens/closes and its Install link navigates;
  screenshot opens the real 1280px image; plan-command copy reports actual success.
  All inspected pages have no horizontal document overflow. Code blocks scroll
  locally on mobile. Fresh homepage resource entries have no external hosts.
- Detector ran once. Its four advisory black-text findings come from rendering
  raw ItsyKit fragments without their layout; the actual compiled homepage uses
  the approved system stack and #1f2937 ink. No source rule sets those elements
  to literal black. Pass this to the reviewer rather than adding phantom fixes.
- Screenshots were captured from top after native transitions settled. Home is
  full-page at 1440 and390 CSS widths. Installation is full desktop and first
  viewport mobile; Source is full desktop; error/mobile-menu are mobile viewports.
  T3 proportionally resamples desktop PNGs; mobile PNGs are 2x.
- The owner explicitly chose GUI first, then allowed "Layout guidance, real GUI
  (Recommended)" with new simplicity/Rust messaging. This supersedes exact comp
  reproduction for this site. Comp exploration and authority-change evidence are
  preserved under review/website-comp-exploration; its gates were not passed or
  claimed to be passed. The current direction contract is code-led.

No site is deployed and no public release or repository visibility was changed.
The actual GitLab source URL requires sign-in; the Source page makes that clear.
