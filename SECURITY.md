# Security

Do not include tokens, session cookies, API keys, data directories or private backups
in public issues. Review diagnostics before sharing. Report vulnerabilities through
a private channel once a public repository and security contact have been selected.

Use a private network or HTTPS reverse proxy. Keep ALLOWED_HOSTS explicit and never
expose setup codes. Plex owner verification and local setup authorization are both
required. Optional integration tests only request known read-only service endpoints;
redirects and automatic TLS-verification bypasses are disabled.

Back up configuration privately before upgrading. No application update requires
mounting the Docker socket. Do not mount another installation's /data simultaneously.
