# Releasing

The source lives on GitLab. GitLab push-mirrors every branch and tag to
[github.com/mycelium-app/mycelium](https://github.com/mycelium-app/mycelium), and GitHub Actions builds
and publishes each `vX.Y.Z` tag. Never push to GitHub directly: the next mirror run overwrites it.

## Cut a release

1. Add a `## vX.Y.Z` section to the top of `CHANGELOG.md`. It becomes the release notes.
2. Commit it as `fix: [ai] vX.Y.Z: <summary>` (or `feat:`) and tag the commit `vX.Y.Z`.
3. Push `main` and the tag to GitLab with `git push origin main vX.Y.Z`. The mirror reaches GitHub
   within five minutes; starting the mirror from GitLab's API makes it immediate.

4. The tag starts the `Release` workflow on GitHub. It publishes nothing until every job succeeds.
5. Check the published release, not your build:

   ```sh
   ci/verify-release.sh vX.Y.Z
   docker pull ghcr.io/mycelium-app/mycelium:X.Y.Z
   ```

## What the workflow publishes

| Job | Output |
|---|---|
| `binary` | `mycelium-linux-x86_64`, a static musl build of the node, control plane and CLI |
| `desktop-web` | `mycelium-desktop-linux-x86_64.deb` and `.tar.gz`, `mycelium-web.tar.gz` |
| `android`, `sign-android` | `mycelium-android.apk`, signed with the key in the `release` environment. The signing job fails when the APK's versionCode or versionName does not match the tag or does not exceed the previous tag. |
| `image` | `ghcr.io/mycelium-app/mycelium:X.Y.Z`. It reuses the `binary` and web builds. |
| `local-speech-image` | `ghcr.io/mycelium-app/mycelium-local-speech:X.Y.Z`. The optional speech to text runner from `deploy/local-speech`. |
| `flake` | `mycelium-flake.tar.gz` for NixOS and home-manager |
| `release` | A GitHub release with every file, its `.sha256`, `install.sh`, `install.ps1` and a `latest` file holding the tag. The release stays a draft until every upload succeeds. |
| `latest` | Marks the newest published release as latest on GitHub and moves `:latest` of each image to it. A tag whose release failed is never latest, and an older release that finishes late does not replace a newer one. |

Pushes to `main` that change a lockfile run the build jobs without publishing. They keep the GitHub
Actions caches warm, since a tag run can only restore caches made on `main`.

## Update a running control plane

A deployment that follows `:latest` picks up a release by pulling the image and restarting the
service; one that pins a version changes the tag to `ghcr.io/mycelium-app/mycelium:X.Y.Z` first.
Nothing else changes: the same port (8080), environment, data volume and database. The control
plane runs its migrations when it starts, so `/readyz` answers 503 until they finish while
`/healthz` stays 200. It is updated once `GET /api/v1/version` returns `{"version":"vX.Y.Z"}`.
Nodes update themselves to the control plane's version after it.

A control plane can ask for its own update. It checks the release marker every 10 minutes, and
when the newest release is newer than itself it POSTs once to `MYCELIUM_UPDATE_HOOK_URL`, with
`MYCELIUM_UPDATE_HOOK_TOKEN` as a bearer token; a failed call is retried at the next check. With
Watchtower that is its HTTP API:

- Watchtower runs with `--http-api-update` (and `--http-api-periodic-polls` to keep its daily run)
  and `WATCHTOWER_HTTP_API_TOKEN` set to a generated token. Its API listens on port 8080 of the
  Watchtower container, so give it a network the control plane shares, without publishing the port.
- The control plane gets `MYCELIUM_UPDATE_HOOK_URL=http://<watchtower>:8080/v1/update` and
  `MYCELIUM_UPDATE_HOOK_TOKEN` set to the same token.
- Check: within 10 minutes of a release, `GET /api/v1/version` reports it, and the control
  plane's log says "asked the update hook to install Mycelium vX.Y.Z".

## Signing key

The Android key is the `ANDROID_KEYSTORE_BASE64` and `ANDROID_KEYSTORE_PASSWORD` secrets of the
`release` environment, which only `v*` tags can use. Its SHA-256 certificate fingerprint starts
`AB:C5:7E:2E`. A different key cannot update an installed app, so keep the backup safe.
