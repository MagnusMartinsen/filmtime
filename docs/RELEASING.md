# Private preview release checklist

1. Create MagnusMartinsen/filmtime as a PRIVATE repository. Push only the reviewed
   source export, never the live server directory. Do not change visibility yet.
2. Run Verify on the selected commit. Review README screenshots and asset notices.
3. Run Publish container manually on main. The matrix builds and tests both native
   AMD64 and ARM64 images. The GitHub account must have the relevant hosted runner
   access and Actions minutes; a pending runner is not a successful ARM64 test.
4. Only after both installation tests pass does the workflow assemble version and
   latest image tags. Record the Actions run and resulting manifest digest.
5. Keep the package private. GHCR creates packages privately by default; confirm
   repository inheritance and package visibility in GitHub settings.
6. Pull each architecture on suitable hardware and verify setup, Plex login and
   both libraries. CI fixtures do not replace a real Plex/account integration check.
7. Making the repository/package public is a separate owner decision after review.

The workflow uses GITHUB_TOKEN with contents:read and packages:write, scoped to
its publishing jobs. Do not store a personal publishing token in the repository.

Official references:
- https://docs.docker.com/build/ci/github-actions/multi-platform/
- https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry
