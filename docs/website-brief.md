# Public cpgit website

Status: GUI-first composition approved in user chat. Messaging emphasizes
simplicity, speed and the Rust implementation, without unmeasured benchmarks.

Proposed lead: **Simple Git hosting. Built in Rust.** Supporting copy should
connect the small native service to getting directly to repositories, keys and
permissions. Keep the real GUI as the dominant product proof.

The generated concept compresses its GUI region. The real capture has a 1280×800
aspect ratio; preserving it makes the preview taller. The owner explicitly approved treating the
generated concept as layout guidance and using the real GUI at its natural
proportions. Continue with the approved structure and new messaging.

- Job: help a developer considering self-hosted private Git understand cpgit,
  inspect the actual management UI and follow a short installation guide.
- Product: cpgit, free and open source, MIT. Management only, native Git/OpenSSH;
  admins and regular users, current repository roles, email OTP. Preserve the
  approved familiar standard identity and GitHub/Gitea quality bar.
- Surface: one public product page plus an installation guide, separate from the
  installed console. ItsyKit layouts, ordinary HTML/CSS and minimal JavaScript.
  No signup, pricing, contact service, blog or dependency expansion is required.
- Proof and action: actual local GUI captures with clearly synthetic content;
  install instructions matching the existing package. Make prerequisites visible:
  Linux/systemd, native Git/OpenSSH, Python 3.11+, dedicated Git data filesystem,
  domain and SMTP relay. Do not claim a one-command production installation,
  tested public GUI deployment or a published binary release.
- Installation sequence: obtain the package, prepare configuration, run the
  read-only installer plan, deliberately apply it, open the GUI and verify email
  sign-in. Explain HTTPS versus reverse-proxy configuration in the guide.
- Open publication facts: public source URL, downloadable release URL, production
  domain and destination. Local previews can proceed without inventing these.
  An unauthenticated request to the current GitLab source URL redirected to its
  sign-in page on 15 November 2026. Do not describe that repository as a verified
  publicly accessible source download or change visibility without authorization.
- Delivery: local, reviewable site and documented ItsyKit dev/status commands.
  Deployment, changing repository visibility and publishing a release need
  separate owner authorization. Existing activated Git service is untouched.
