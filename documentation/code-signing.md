# Code signing

Aurora's media-key tap (`CGEventTap`, enabled by default — see `[media_keys]`
in the [configuration](configuration.md)) needs the Accessibility permission,
and that grant is tied to the binary's **code signature**. That is the whole
reason a signed binary matters here.

## Ad-hoc (free, default)

```bash
./scripts/sign.sh
```

`codesign --sign -` self-signs the binary. The grant for the tap works, but
the signature is recomputed from the binary's contents on every build, so
after each rebuild the user may be asked to re-allow the tap in System Settings →
Privacy & Security → Accessibility. Fine for local/FOSS development.

## Developer ID (stable signature)

```bash
./scripts/sign.sh --developer-id "<identity>"
# or
AURORA_SIGN_IDENTITY=<identity> ./scripts/sign.sh
```

The signature is stable across rebuilds and releases, so the Accessibility
grant survives them. Requires the paid Apple Developer Program ($99/yr) and a
*signed* binary; distribution to other machines also needs notarization
(`xcrun notarytool submit … --staple`), which needs the same account and
credentials.

There is no free way to get an Apple Developer ID; ad-hoc is the honest FOSS
default. Notarization and shipping to the world is a release decision for the
releaser, not a default for local builds.
