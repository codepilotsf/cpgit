# Documentation design inheritance

Disposition: reconciled the replaced public header and documentation components. Fresh documenter subagent used the installed degraded role contract; no inline-role substitution.

## Scope and evidence

Read `website/PRODUCT.md`, `website/DESIGN.md`, `website/.impeccable/design.json`, the finish review, and the global skill's `reference/document.md` and degraded documenter contract. Inspected `website/site/_header.html`, `_navigation.html`, `docs.layout.html`, `_docs-nav.html`, `css/theme.css`, `css/global.css`, `css/typography.css`, `css/navigation.css`, `css/ui.css`, `css/vendor/prewind-1.3.1.css` and `js/site.js`. Opened `docs_desktop.png`, `docs_mobile_closed.png`, `docs_mobile_open.png` and `docs_header_scrolled.png` in this review directory.

The captures corroborate the brand/Docs/GitHub inventory, restrained flat documentation composition, current-guide chapters, native mobile disclosure and header above scrolled content. Source establishes exact dimensions and behavior; no new browser or computed-style run was performed in this pass.

## Files changed

- `website/DESIGN.md`: replaced obsolete popover and standalone-guide descriptions with the sticky translucent header, desktop documentation sidebar, native mobile disclosure and progressive current-page/chapter navigation. Recorded navigation opacity in the existing component token and added the documentation-navigation component using inherited primitive references. Distinguished current semibold docs h1 from the homepage's bold display role.
- `website/.impeccable/design.json`: updated the public navigation snippet, added a self-contained documentation-navigation snippet, recorded the 768px documentation breakpoint and removed the replaced popover's motion/breakpoint metadata. All other component snippets, palette metadata, typography metadata and narrative remain unchanged.
- `.impeccable/review/website/docs/design-inheritance.md`: this evidence report.

## Five-line system summary

Palette: inherited Action Blue `#245bd6`, Pale Blue `#edf3ff`, Deep Blue `#173c84`, cool neutral inks and white remain unchanged; theme.css supplies the same values.
Type: inherited system sans fluid display/headline/title/body/label scale and code-only monospace remain unchanged; typography.css and docs.layout.html establish semibold docs h1 at the existing display size.
Layout: existing 1360px container and 70ch reading measure; 15rem sidebar from 768px, sticky at 6rem within `calc(100dvh - 7rem)`; native in-flow disclosure below 768px.
Depth and shape: existing 8px corners and 1px rules; no content shadows; top-0 header at z-index 50 with white alpha .8 and 16px backdrop blur.
Named rules: Shared Identity, Familiar Type and Flat Surface are retained verbatim, along with existing do/don't guardrails and console scope.

## Verification and uncaptured drift

JSON parses with schemaVersion 2. Direct comparison against HEAD confirms the complete colors, typography, rounded and spacing frontmatter blocks are byte-identical. Diff whitespace check passed. No application code, root product/design documents, Git state or deployment was changed by this pass.

Not canonized or repaired: dormant starter/admin/popover CSS and the incumbent unused guide-title token remain outside this task's component reconciliation; they do not establish active public components or a new visual world. External GitHub publication and runtime interaction checks are the parent's completion dependencies, not claims made by this documentation pass.
