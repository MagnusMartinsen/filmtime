# Filmtime installation / Installation

Build a private instance: `docker compose -f compose.example.yaml up -d --build`.
Open http://localhost:8110/setup and retrieve the one-time setup code locally:
`docker compose -f compose.example.yaml exec filmtime filmkvall setup-code`.
Sign in to Plex, select a server you own, and enter its internal address as reachable
from the container. `localhost` refers to this container, not the Plex host.

For LAN or reverse-proxy access, set BIND_ADDRESS and ALLOWED_HOSTS explicitly
using .env.example as a guide. ALLOWED_HOSTS contains exact host names including
ports, without schemes. Keep the installation code private. Setup does not grant
administration to the first public visitor. Use HTTPS for remote access.

The app stores private configuration and cache under /data. Back up this volume
privately and consistently before upgrades. Existing env-based installations are
imported atomically into installation.json; original configuration files and cache
remain untouched. Corrupt configuration fails closed. Never share /data, .env,
backups, session files or diagnostic output containing tokens.

After setup, sign in with Plex. Configure optional Radarr, Sonarr, Seerr and Tautulli
connections in Admin. AI profiles and account approval retain their existing admin
controls. Only Plex is required to browse and search your authorized libraries.

This is a private preview licensed under MIT. Version 0.15.0 has passed native AMD64 and ARM64 builds and installation tests
on GitHub Actions and is available privately on GHCR.

## Recovery / Återställning

`docker compose -f compose.example.yaml exec filmtime filmkvall check-config`
validates configuration without displaying credentials. A corrupt configuration
never opens setup again. For recovery, stop Filmtime, mount your verified decrypted
installation.json read-only into a temporary container, and run
`filmkvall restore-config /recovery/installation.json` against the same /data volume.
The command refuses to overwrite a running instance or switch to another Plex
server. Restore the corresponding user settings and secrets from the same private
backup when necessary. Keep backups encrypted outside the container. Cache files
and sessions are not included in the installation document.

Each /data volume permits one Filmtime process. The instance lock uses Rust's
standard-library file lock: https://doc.rust-lang.org/std/fs/struct.File.html#method.try_lock

## Reverse proxy

Expose Filmtime at the root of its own hostname. Forward to the container's port
8110, preserve the original Host header and set X-Forwarded-Proto to the original
scheme. Add that exact hostname to ALLOWED_HOSTS, retaining 127.0.0.1:8110 for
container health checks. TLS terminates at your proxy. Subpath hosting is not
supported. With Nginx Proxy Manager, select HTTP and the Filmtime container name
on a shared Docker network; do not make the Docker socket available to Filmtime.

## Configuration and supported scope

installation.json is the authoritative document for Plex identity, optional
service connections, setup choices and job intervals. Legacy source files are
imported once. User access, AI secrets/profiles and user preferences retain their
separate private stores; they are not exported with diagnostics. Environment
values take precedence and are identified in Admin.

This version supports one Plex server and one connection of each optional service
type. Select libraries during initial setup. Changing to a different Plex server
requires a separate data volume. A changed address for the same Plex server can
be saved in Admin when it is not controlled by an environment variable, and takes
effect after a container restart. Allowed hosts remain deployment configuration.
Seerr is optional; without it, browse/search still work but external trends and
translated metadata may be unavailable. No direct TMDB adapter is included.

For rollback immediately after migration, use the previous image with the original
private Compose configuration. Legacy source files remain intact. Later changes
made to canonical connection settings are not copied back to those legacy files;
use a consistent encrypted backup when reverting subsequent configuration edits.

## Upgrade validation

Preserve the same named data volume and back it up consistently before upgrading.
Build the new image, run `tests/installation-smoke.py <image>` against synthetic
volumes, then recreate only the app service. Verify `/health`, sign-in and both
media libraries. A source package is not a data backup. For rollback, retain the
previous image and a verified matching private configuration snapshot.

No public registry image is assumed. The example uses a local build and supports
Plex-only setup; optional Radarr, Sonarr, Seerr, Tautulli and AI endpoints are
configured in Admin. The indexer source is included for development but a local
AI/index stack is not automatically provisioned by the minimal Compose file.

## Prebuilt images

Use compose.registry.yaml instead of compose.example.yaml. Set FILMTIME_VERSION
in .env to a published version; the initial target is 0.15.0. Docker chooses the
matching AMD64 or ARM64 image. Version 0.15.0 is published for both architectures. The package stays private
during the review phase.

For a private package, authenticate with `docker login ghcr.io -u YOUR_GITHUB_LOGIN`
and enter a GitHub token with read:packages when prompted. Never paste the token
in a shell command, repository file or issue. Your account must have package access.

Then run `docker compose -f compose.registry.yaml up -d` and retrieve the setup
code with `docker compose -f compose.registry.yaml exec filmtime filmkvall setup-code`.

AMD64 has been locally tested; both AMD64 and ARM64 passed native GitHub Actions
builds and synthetic installation tests. This is not a claim that every NAS,
Raspberry Pi model or real Plex configuration has been tested. See docs/RELEASING.md.
