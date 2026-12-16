# Signing macOS releases

The [release workflow](../.github/workflows/build.yml) builds a universal Mac app for Apple silicon and Intel. It uploads the DMG and app archive only after signing, notarization and verification succeed. Windows and Linux build independently. All three jobs use the same GitHub draft, which still requires manual publication.

## One-time setup

1. Enroll in the [Apple Developer Program](https://developer.apple.com/programs/enroll/). The Account Holder creates a [Developer ID Application certificate](https://developer.apple.com/help/account/certificates/create-developer-id-certificates/) for distribution outside the Mac App Store. In Keychain Access, export that certificate with its private key as a password-protected `.p12`.
2. In [App Store Connect](https://appstoreconnect.apple.com/access/integrations/api), enable API access if needed. Create a **Team Key** with the **Developer** role. Save its issuer ID, key ID and the `.p8` file. Apple only offers the private key download once.
3. Open **macos-signing** in [Settings → Environments](https://github.com/obrien-k/waiting-game/settings/environments). This environment is already restricted to **tags** matching `v*`. Protect release tag creation and consider requiring reviewer approval before this job can use the signing credentials.
4. Add the following six **environment secrets**. Keep the original files and passwords in secure storage outside the repository.

| Name | Value |
| --- | --- |
| `APPLE_CERTIFICATE` | Single-line base64 of the exported `.p12`. On macOS, `base64 -i /path/to/signing.p12 \| pbcopy` copies it to the clipboard. |
| `APPLE_CERTIFICATE_PASSWORD` | Password chosen when exporting the `.p12`. |
| `APPLE_SIGNING_IDENTITY` | Full certificate name, including the team ID, e.g. `Developer ID Application: Example Studio (ABCDE12345)`. Use the quoted name from `security find-identity -v -p codesigning` without the surrounding quotes. |
| `APPLE_API_ISSUER` | App Store Connect issuer UUID. |
| `APPLE_API_KEY` | Team key ID. |
| `APPLE_API_KEY_P8` | Raw multiline contents of the downloaded `.p8`, including the BEGIN and END lines. |

The Mac job compiles before receiving any Apple secrets. In the packaging step, [Tauri](https://v2.tauri.app/distribute/sign/macos/) imports the certificate into a temporary keychain. The [signing script](../scripts/sign-macos.sh) writes the API key to a private temporary file and removes it when the step exits. Local development builds require no credentials.

## First signed beta

- Use a **new** version tag that contains this workflow and matches the version in `src-tauri/tauri.conf.json`. Keep the package and Cargo versions in sync. The published `v0.4.0` tag still points to the earlier workflow.
- After pushing the tag, approve the Mac deployment if required. Allow extra time for Apple's first submission. Tauri signs and notarizes the app and staples its ticket before creating the signed disk image. The script submits the DMG separately and staples its own ticket.
- If a credential is absent or Apple rejects a submission, the Mac job fails without uploading new Mac files. Check the failed step and Apple's submission ID. After correcting the credentials, rerun the failed job against the same unpublished tag. Use a new tag for code changes.
- Before publishing, check that all three jobs succeeded for the same commit. Download both Mac files from the draft and test each on a Mac that hasn't previously run this build. Confirm that the app opens normally and that existing progress loads. Publish the draft as a pre-release when ready.
