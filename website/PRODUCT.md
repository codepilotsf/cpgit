# cpgit public website

Inherits product truth, MIT licensing and the familiar visual identity from
[the project product brief](../PRODUCT.md) and [design system](../DESIGN.md).

This site uses ItsyKit 0.22.0 with ordinary HTML/CSS and minimal JavaScript.
Its job is to explain cpgit, show the actual management console and make
installation instructions easy to follow. The installed console remains Rust.

The owner approved the GUI-first structure and explicitly allowed the generated
mockup to serve as layout guidance with the real screenshot at natural
proportions. Messaging emphasizes simplicity, speed and Rust, without invented
benchmark figures. The full approval and direction contract are under the parent
project's .impeccable directory.

Develop the website and service together at [codepilotsf/cpgit](https://github.com/codepilotsf/cpgit).
The public website runs at cpgit.codepilot.com. The existing Linux x86-64 installer preview is immutable;
it predates the essentials source update. Keep those availability boundaries
explicit in the documentation. Additional release publication and Git-service
deployment have their own authorization.

The public documentation extends the existing site as a reading surface, using
ItsyKit's documentation as the layout reference: grouped sticky navigation,
current-page chapters, a readable article and mobile disclosure navigation.
The header contains the home brand, Docs and an accessible GitHub icon button,
above scrolling content with a translucent blurred background.

Document the capabilities of the published installer separately from the
current source. Keep production operations and acceptance records outside the site.
