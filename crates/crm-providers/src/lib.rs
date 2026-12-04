//! Network: DAT fetch/update and artwork providers.
//
// Hard rules baked into this crate's design:
// * DAT-o-Matic download pages must NEVER be scraped (ToS gate + multi-day IP ban);
//   No-Intro arrives by manual import, header XMLs from public mirrors only.
// * Redump (redump.info) downloads are login-free and auto-updatable.
// * Art: libretro-thumbnails via the GitHub tree API + raw.githubusercontent.com;
//   git symlink blobs must be followed and their final URL recorded.
// * Polite user-agent, rate limiting, every fetched answer carries provenance.
//
// Feature-gated so offline builds stay offline. Nothing here yet — v1 is local-only.

#![forbid(unsafe_code)]
