# cpgit public website

An ItsyKit 0.22.0 site using ordinary HTML/CSS and minimal JavaScript. Product
truth and the shared design system live at the parent repository root. The
owner chose the GUI-first layout with the real console image at its original
proportions and messaging about simplicity and Rust.

## Local preview

From the cpgit repository root, prepare the download assets:

```sh
bash scripts/package
mkdir -p website/site/downloads
cp .local/packages/cpgit-0.1.0-linux-x86_64.tar.gz website/site/downloads/
cd website/site/downloads
sha256sum cpgit-0.1.0-linux-x86_64.tar.gz > cpgit-0.1.0-linux-x86_64.tar.gz.sha256
```

These filenames describe the current Linux x86-64 preview package. Build on a
compatible Linux host; they are not cross-compilation or release commands.
The generated binaries and checksums are ignored by Git. Recreate them before
previewing the download page or preparing a separately authorized deployment.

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
no administrator email or production deployment destination is configured.

## Publication status

This is a local preview, not a public release or deployed website. The current
GitLab repository redirects anonymous visitors to sign-in; the source page says
so. Public repository access, release hosting and the site's production domain
remain owner decisions. Do not invent public URLs or advertise verified
fresh-host installation, certificate renewal or real email delivery.
Deployment and source visibility changes require separate authorization. Do not
use the activated Git server for disposable installer tests.
