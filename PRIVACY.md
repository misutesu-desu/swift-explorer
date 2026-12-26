# Swift Explorer privacy policy

This policy covers Swift Explorer 0.11.0 for Windows and Linux.

Swift Explorer reads file names, paths, sizes and dates to list, sort and search folders. It reads file contents for tasks such as previews, copying and extracting archives. It does not send your files, folder paths, searches or passwords to the developer or GitHub. It sends no usage analytics or crash reports.

## Saved folders and settings

Swift Explorer saves bookmarks, open tab paths, the active tab and up to 30 recent folder paths so you can return to them. It also remembers which folders you group by date, the sort order and view of up to 500 folders where you changed them, your display and background preferences, and when it last checked for updates.

These settings stay in a plain-text file between sessions. Anyone who can read the file can see the saved paths.

| System | Settings file |
| --- | --- |
| Windows | `%APPDATA%\SwiftExplorer\config.json` |
| Linux | `$XDG_CONFIG_HOME/SwiftExplorer/config.json` (usually `~/.config/SwiftExplorer/config.json`) |

Right-click a recent folder and choose **Clear recent list** to erase recent folder history. Remove bookmarks and close tabs separately. To reset saved preferences and paths, exit Swift Explorer completely, including any background process, then delete `config.json`. If you used an older release, also delete `HizliGezgin/config.json` under the same configuration root. Swift Explorer can load that file when the current one is missing.

To reset the window layout, delete the separate `app.ron` file while the app is closed. On Windows it is in `%APPDATA%\io.github.misutesu_desu.SwiftExplorer\data\`. On Linux it is in `$XDG_DATA_HOME/io.github.misutesu_desu.swiftexplorer/`, usually under `~/.local/share/`.

## Folder passwords

When you set a folder password, Swift Explorer writes a random salt and a password verifier to `.swift-explorer-folder-lock-v1` inside that folder. It uses PBKDF2-HMAC-SHA256 with 600,000 iterations to check the password locally. It does not save the password itself.

The lock controls access within Swift Explorer. It does not encrypt files or prevent other programs from reading them. Removing the password in Swift Explorer deletes the verifier file. Resetting preferences leaves it in place.

## Network activity

Automatic updates are on by default. While running, including in the background, Swift Explorer checks [GitHub Releases](https://github.com/misutesu-desu/swift-explorer/releases) for `latest.json` about once an hour. It can retry after 10 minutes if a check fails. GitHub and its download servers receive your IP address and request headers. The app identifies itself and its version in the User-Agent header.

On Windows, an update check can download a new executable and replace the current one after verifying its SHA-256 checksum against the release metadata. On Linux, the app offers a link to the release. Turn off **Install updates automatically** to stop scheduled checks. **Check for updates now** still contacts GitHub. Scoop and Flatpak installations skip the built-in updater.

If you use a network drive or a synced folder, your operating system or sync service may transfer files, including folder lock files, to another device or server. Copying files can place their paths on the system clipboard. Opening a file in another app gives that app access to it.
