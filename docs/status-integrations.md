# Live disk status outside Pira

Pira can publish the latest confirmed live NVMe sample locally on Linux.
Publishing is optional and independent of your desktop environment. To open Health directly, use
`pira-desktop --health`; opening it does not run a drive check. You
don't need a panel or shell extension to use Health.

## Local status

In **Health**, open the drive card’s **⋯** menu and choose **Start live updates**. Open
**Use readings in another app** there, then choose **Turn on sharing**. Run `pira health-status` to read versioned JSON with the sample
time, temperature, and SMART warning category. Pira shows **Sharing is on** when a private snapshot is available. A GNOME extension, KDE
Plasma widget, or any other local tool can consume the command. Publishing
does not install or add a widget to your desktop. Use the CLI from the same
build as the desktop app.

If no valid recent sample exists, the output reports `state: "unavailable"`
with no temperature or warning category. Reading the output never queries
disks, starts UDisks, or opens a password prompt.

## Waybar

1. Use the CLI and desktop from the same Pira build. In **Health**, select
   the NVMe drive, start live updates from the drive card’s **⋯** menu and turn on sharing under **Use readings in another app**.
2. Add `"custom/pira-health"` to your chosen `modules-left`, `modules-center`,
   or `modules-right` list, and add this module to your existing config:

   ```jsonc
   "custom/pira-health": {
     "exec": "pira health-status --format waybar",
     "return-type": "json",
     "interval": 15,
     "escape": true
   }
   ```

   If the CLI is not on your Waybar process's PATH, use the absolute path of the
   matching Pira CLI. No sudo or permissions changes are required.

The text is the temperature, or a status label when temperature is missing.
The tooltip distinguishes drive warnings, no reported warnings, and unknown
condition. Its age is measured from the confirmed drive sample. Optional CSS
targets are `#custom-pira-health.warning`, `#custom-pira-health.unknown`,
and `#custom-pira-health.offline`. Never present a stale or unknown reading as
a healthy disk.

Only the sample time, temperature and SMART warning category are exported to
an owner-only runtime folder during opt-in sharing. A stop, pause, or normal
page exit withdraws the snapshot; after an unexpected exit the snapshot
expires within 150 seconds from the sample. No serial numbers, paths, or
passwords are included. Status sharing is not restored on startup.

See the [Waybar custom module reference](https://github.com/Alexays/Waybar/blob/master/man/waybar-custom.5.scd)
and [Pira's permission model](permission-model.md).

## macOS and Windows

These integrations are not shipped yet. The same small status view should
render in a native macOS [menu-bar status item](https://developer.apple.com/documentation/appkit/nsstatusitem)
or Windows [notification-area icon](https://learn.microsoft.com/en-us/windows/win32/shell/notification-area),
only after the corresponding drive provider is implemented and tested. Keep
the menu process unprivileged. Any future persistent background monitoring
or system alerts need separate opt-in and must not report stale data as live.
