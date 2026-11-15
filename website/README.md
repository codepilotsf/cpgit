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
MIT notice. The public pages load local assets only. The native mobile popover
and reduced-motion-aware page transitions come from the ItsyKit starter.
Theme edits map its tokens to cpgit's approved neutral/blue identity. There are
no new custom component selectors or a separate styling system.

## Pages and content

- `site/index.html`: GUI-first product page and capability summary.
- `site/install.html`: prerequisites, complete plan/apply commands and proxy mode.
- `site/source.html`: current repository access, source build and MIT license.
- `site/main.layout.html`, `site/_navigation.html`: shared public shell.
- `site/js/site.js`: progressive clipboard copying with manual fallback.
- `site/images/management-console.png`: actual local console capture using
  synthetic people/repositories. The generated design mockup is not served.

Update ordinary text in HTML. Page title/description use leading ItsyKit settings
comments. Secrets, configuration, agent guidance and runtime files remain private.
The bundled admin templates are unused; no Blog or Contact app is enabled and
no administrator email is configured.

## Publication and deployment

The owner authorized the website and its clearly labeled installer preview at
https://cpgit.codepilot.com. The current branch has a saved HTTPS destination on
the existing ItsyKit host; no Git-service or server upgrade is part of this
website rollout. Use `itsy status` to inspect the configured branch and target.
`itsy deploy` requires clean committed source and publishes only that snapshot.

The initial activation and public verification are recorded in
[the deployment report](../docs/deployments/2026-11-15-public-website.md).

The current GitLab repository redirects anonymous visitors to sign-in; the source
page says so. Source visibility remains a separate owner decision. Preserve the
preview labels: actual fresh-host installation, real email delivery and public
HTTPS for an installed cpgit service still need target acceptance. The website's
own certificate does not establish that acceptance.

Future deployments and releases require authorization. Do not use the activated
Git server for disposable installer tests.
