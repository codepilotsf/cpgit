# cpgit public website

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Developers and operators who want to host private Git repositories on a Linux
server, and collaborators who need to clone, push, or browse those repositories.

## Product Purpose

Explain what cpgit does, show the management console, and help visitors install
the service or find the right guide.

## Positioning

cpgit is a self-hosted Git service built in Rust. Native Git and OpenSSH handle
clones and pushes. The browser console manages repositories, users, SSH keys,
and access.

## Operating Context

The public website runs at cpgit.codepilot.com and uses ItsyKit with ordinary
HTML, CSS, and minimal JavaScript. The website and service share the
[codepilotsf/cpgit repository](https://github.com/codepilotsf/cpgit). The guided
installer is available at https://codepilot.com/cpgit. The installed console
runs in the separate Rust service.

## Capabilities and Constraints

The website covers installation, browser access, repository management,
permissions, code browsing, pull requests, transfers, service status, and
recovery. Service deployment and package publication require separate
authorization. See the [service product brief](../PRODUCT.md) for the product's
operating constraints.

## Brand Commitments

The product name is cpgit and it uses the MIT License. The owner approved a
homepage centered on an actual console screenshot at its natural proportions.
Copy should emphasize simple Git hosting and the Rust implementation. The
website inherits the identity described in [DESIGN.md](DESIGN.md).

## Evidence on Hand

The homepage uses a [real console capture](site/images/management-console.png)
with sample repositories. The approved direction is recorded in
[the project’s design artifacts](../.impeccable/). The repository's
[verification record](../docs/verification.md) documents tested behavior.

## Product Principles

- Lead readers to the guided installer and the information they need to run it.
- Show product capabilities through the actual interface and concrete examples.
- Describe the current build in public guides. Keep operational records separate.
- Describe performance in terms the available evidence supports.
