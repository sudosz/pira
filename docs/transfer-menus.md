# File-manager menus for Pira Transfer

These optional Linux actions open Pira's transfer review with the selected local
paths (up to 256 files or folders). They do not start a copy,
choose a destination, change clipboard behavior,
or replace the file manager's normal Copy/Paste. Use a Pira desktop build that
supports `pira-desktop --transfer [SOURCE ...]`, and make sure `pira-desktop` is
available on the file manager's PATH. The package does not register these
actions for you.

## Dolphin (current KDE Frameworks)

From this repository's root, copy the supplied service menu into your own data
directory. A pre-existing file with the same name is not overwritten.

```sh
source=packaging/linux/file-managers/io.github.sudosz.pira.transfer.desktop
dir="${XDG_DATA_HOME:-$HOME/.local/share}/kio/servicemenus"
target="$dir/io.github.sudosz.pira.transfer.desktop"
(
    set -e
    mkdir -p -- "$dir"
    staged=$(mktemp "$dir/.pira-transfer.XXXXXX")
    trap 'rm -f -- "$staged"' EXIT
    install -m 700 -- "$source" "$staged"
    ln -T -- "$staged" "$target"
)
```

In Dolphin, reopen the file manager if necessary and right-click a local
selection to choose **Copy with Pira…**. A selection containing non-local KDE
URLs is not supported by this action. To remove the menu, remove only the
`io.github.sudosz.pira.transfer.desktop` file you added. For background and
older KDE paths, see [KDE's service menu documentation](https://develop.kde.org/docs/apps/dolphin/service-menus/).

## GNOME Files (Nautilus)

From this repository's root, copy the supplied script into your own Nautilus
scripts directory. No Python extension or elevated access is required.

```sh
source=packaging/linux/file-managers/nautilus-copy-with-pira
dir="${XDG_DATA_HOME:-$HOME/.local/share}/nautilus/scripts"
target="$dir/Copy with Pira"
(
    set -e
    mkdir -p -- "$dir"
    staged=$(mktemp "$dir/.pira-transfer.XXXXXX")
    trap 'rm -f -- "$staged"' EXIT
    install -m 700 -- "$source" "$staged"
    ln -T -- "$staged" "$target"
)
```

Right-click a local selection and choose **Scripts → Copy with Pira**. The
script does nothing when Nautilus passes no local selection. To remove the
action, remove only the script you added. See [GNOME's file manager documentation](https://help.gnome.org/gnome-help/nautilus-behavior.html.en).

## Thunar

In **Edit → Configure custom actions**, add an action named **Copy with Pira…**
with the command `pira-desktop --transfer %F`. Leave `%F` unquoted and on its
own. Set the file pattern to `*` and enable the appearance conditions for the
regular file types and directories you want to send to Pira. Remove the action from the same
dialog to opt out. See [Thunar's custom action documentation](https://docs.xfce.org/xfce/thunar/custom-actions).

Mixed file/folder menu visibility can depend on the file-manager version; the action forwards one argument per selected path. No action is installed automatically. In each case the review window and its own validation determine which of the
selected items can be copied; menu visibility does not promise that every item
type is supported.

## Windows Explorer (experimental, one file)

On Windows 11, this classic per-user action is under **Show more options**.
It opens Transfer with **one file** selected; it does not choose a destination,
copy immediately, or replace Windows Copy/Paste. The initial action does not
cover folders, selections with more than one file, or the modern first-level
menu. Pira refuses non-drive-letter paths, reparse points, and missing files
before opening this review. Drive-letter mappings are not independently
classified as local or remote.

With Python on Windows, use a trusted Pira build that includes
`--transfer-explorer-file`, extracted to a stable directory you control.
From the repository root, generate a new **unregistered** file:

```powershell
python packaging/windows/export-transfer-menu.py --exe "$HOME\Apps\Pira\pira-desktop.exe" --output Pira-Explorer.reg
```

The exporter refuses an existing output file or an already registered Pira
verb. Nothing is registered unless you inspect the output and choose to import
it; the only target key is
`HKCU\Software\Classes\*\shell\io.github.sudosz.pira.transfer`. Do not
import it if that exact key already exists. From an unelevated terminal
use `reg import .\Pira-Explorer.reg` only if you want to opt in.
To opt out, remove **only that exact key** in your own Registry Editor or run
`reg delete "HKCU\Software\Classes\*\shell\io.github.sudosz.pira.transfer"`
without `/f` and confirm the prompt. No administrator access, application
package, clipboard takeover, or default verb change is needed.

The verifier checks native Windows argument parsing and rejection by the
packaged executable without registering the verb. It does not open Explorer.
See [Microsoft's selection model](https://learn.microsoft.com/windows/win32/shell/how-to-employ-the-verb-selection-model)
and [static verb guidance](https://learn.microsoft.com/windows/win32/shell/context-menu-handlers).
