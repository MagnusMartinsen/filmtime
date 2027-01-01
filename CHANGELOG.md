# Changelog

## 0.13.0

- Fresh Docker installations start with an English/Swedish setup wizard, a locally retrieved setup code and verification of Plex ownership.
- Select movie and TV libraries and permitted email addresses during setup.
- Existing private installations migrate integration configuration atomically, retaining users, sessions, AI profiles and cached media.
- Admin provides searchable categories, optional Radarr/Sonarr/Seerr/Tautulli connection forms, separate tests and saves, masked credentials and revision conflict detection.
- Plex library synchronization no longer depends on a Tautulli connection. Synchronization intervals are configurable.
- Offline configuration recovery, single-instance protection, safe diagnostics export, generic Compose examples and synthetic CI checks.
- Public distribution remains pending a project license, asset rights review and release image verification.

## 0.15.0

- Admin metadata audit for movie/TV, paginated missing-field and poster coverage.
- Targeted description/poster cache refresh with preserved cache on upstream failure.
- Deterministic, verified source distribution with manifest, private-data exclusions
  and CI building the extracted source package; hardened portable Compose example.
