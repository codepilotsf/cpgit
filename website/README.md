# cpgit public website

An ItsyKit 0.22.0 site using ordinary HTML/CSS and minimal JavaScript. Product
truth and the shared design system live at the parent repository root. The
owner chose the GUI-first layout with the real console image at its original
proportions and messaging about simplicity and Rust.

## Local preview

The owner-approved Linux x86-64 preview package and checksum are committed under
`site/downloads/`, so a checkout includes the exact published bytes. Do not
rebuild or replace that version in place. A new preview/release needs a new
versioned filename, checksum and separate publication authorization.

Build local packages separately from the repository root with
`bash scripts/package`. That command collects the locked native build's
third-party license/notice files and includes `THIRD-PARTY-NOTICES.txt` alongside
the cpgit MIT license. Local rebuilds do not overwrite the website's publication.

Then, from `website/`:

```sh
itsy dev --port 54841
```

Open the printed local Website URL. Check with `itsy status`. There is no Node
build step. Prewind 1.3.1 is vendored unchanged under `site/css/vendor/`, with its
MIT notice. The public pages load local assets only. The simplified header stays visible at all widths. Documentation uses native
mobile disclosure navigation and reduced-motion-aware page transitions.
Theme edits map its tokens to cpgit's approved neutral/blue identity. Documentation adds a fixed-measure, viewport-bounded sticky sidebar, current-page
link states and anchor offsets that Prewind cannot express. Other styling uses
the existing utilities and tokens.

## Pages and content

- `site/index.html`: GUI-first product page and capability summary.
- `site/docs.html` and `site/docs/`: 14 guides including complete installation,
  configuration, keys/roles, lifecycle, browsing, bundles, status, full-instance
  recovery, security, CLI, troubleshooting and source builds.
- `/install` and `/source` redirect to their corresponding documentation pages.
- `site/main.layout.html`, `site/docs.layout.html`, shared private partials: public
  shell, translucent header and documentation layout.
- `itsy/data/docs.json`: grouped guide navigation.
- `site/js/site.js`: progressive clipboard copying with manual fallback.
- `site/images/management-console.png`: actual local console capture using
  synthetic people/repositories. The generated design mockup is not served.

Update ordinary text in HTML. Page title/description use leading ItsyKit settings
comments. Secrets, configuration, agent guidance and runtime files remain private.
The bundled admin templates are unused; no Blog or Contact app is enabled and
no administrator email is configured.

## Publication and deployment

The site and service share [one GitHub repository](https://github.com/codepilotsf/cpgit).
The header uses the GitHub mark from ItsyKit’s existing
MIT-licensed navigation. Keep the 0.1.0 installer labeled as a preview.
Verify fresh-host installation independently before making support claims.

Building the website locally does not publish a release. Use disposable
environments for all installation tests.
