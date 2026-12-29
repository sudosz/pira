# Native DMG rehearsal (not a published installer)

The manual `Native installer rehearsal` workflow uses the same exact native
portable artifacts and source verification as the existing release pipeline.
`build-and-test.sh` makes a compressed read-only image with Pira.app, the optional
CLI, original notices and build info, and the conventional Applications shortcut.
It validates and mounts the image, checks the exact payload bytes, copies the app
to a disposable directory, and checks the native CLI version. It does not write
to the real /Applications directory or remove user data. This candidate has not
run on native macOS yet. Developer ID signing, notarization and Gatekeeper
acceptance remain separate release requirements; do not bypass OS security.
