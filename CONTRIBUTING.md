# Contributing

Changes must apply consistently to both movies and TV shows. Preserve Plex account
isolation, Host/Origin checks, masked credentials and existing data during migration.
Use synthetic test fixtures. Never commit or package server data, sessions, .env
files or private reports. Run Docker backend tests, installation-smoke.py and the
Playwright suites in tests/. The release allowlist can be reviewed with
`python3 scripts/release-files.py`. License and asset rights remain unresolved;
this checkout must not be published as an openly licensed release yet.
