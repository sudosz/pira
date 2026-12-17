# File-manager menus for Pira Transfer

These optional Linux actions open Pira's transfer review with the selected local
paths (up to 256 regular files in this version). They do not start a copy,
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
regular file types you want to send to Pira. Leave directories disabled. Remove the action from the same
dialog to opt out. See [Thunar's custom action documentation](https://docs.xfce.org/xfce/thunar/custom-actions).

In each case the review window and its own validation determine which of the
selected items can be copied; menu visibility does not promise that every item
type is supported.
