# Permissions in Pira

Pira is a regular desktop app, not an administrator console. Starting the app
or visiting a page does not request elevation. An action that needs access
should name the operation and its scope before invoking the operating system's
prompt. Pira never handles administrator passwords. Declining a prompt leaves
ordinary features usable.

| Task | Permission behavior |
| --- | --- |
| Browse, categorize, scan, or compare | Use current-user access and a folder the user chooses. If a folder is denied, keep accessible results and label the scan partial. Do not retry recursively as administrator. |
| Disk health | Read what the OS already provides. If a specific device needs an authorized read or may wake, offer a separate one-shot action. No report is not a pass, a failure, or sleep. |
| Cleanup, package changes, restore | Review the exact targets and effects first. Use the normal trash, package manager or destination picker when possible. A read authorization never authorizes delete, write, or package changes. |
| Live monitoring | A separate opt-in for one Linux NVMe drive while Health is open. Checks can wake the drive. A persistent background service is not installed. |

## Disk safety boundaries

Health reports what the device or operating system says; it does not run a
self-test, repair a filesystem, change SMART settings, update firmware, erase
data, or change power settings. Inventory is metadata-only. A requested
telemetry read may still wake a device: NVMe requires separate consent, and
direct SATA checks use a standby guard rather than claiming a hardware-wide
no-wake guarantee. Live readings are optional, scoped to one device, and stop
when the Health session ends.

## Platform design

- **Linux:** Prefer existing OS services with discrete, purpose-specific
  [UDisks/Polkit actions](https://storaged.org/doc/udisks2-api/latest/udisks-polkit-actions.html).
  Reading a cached report must not activate UDisks or trigger authorization.
  On the user's explicit NVMe system check, Pira may ask D-Bus to start the
  configured UDisks service on demand and call its read-only
  [SmartUpdate method](https://storaged.org/doc/udisks2-api/latest/gdbus-org.freedesktop.UDisks2.NVMe.Controller.html).
  The operating system decides whether to prompt. No sudo, permanent enable,
  group membership, policy rule, or device permission modification. Live
  checks use both D-Bus and UDisks no-interaction flags. If access expires,
  UDisks restarts, or the drive changes, Pira pauses and shows the timestamp
  of the last confirmed sample. It cannot extend OS permission, and it
  never opens a new authorization dialog on a timer.
- **Windows:** Prefer built-in providers under the existing user token. If
  real-device testing identifies an operation that needs elevation, use the
  [administrator broker model](https://learn.microsoft.com/en-us/windows/win32/secauthz/administrator-broker-model):
  ordinary app, narrowly scoped helper, UAC when invoked. A future helper
  must be signed and installed in a protected location, and accept typed
  requests, not arbitrary commands or paths from the UI.
- **macOS:** Prefer user-selected scope and supported OS providers. Treat
  privacy protections and administrator approval as distinct. If a proven
  feature needs a privileged helper, Apple's
  [Service Management](https://developer.apple.com/documentation/servicemanagement/smappservice)
  path is a separate, signed and approved installation decision, not a way to
  elevate the GUI or bypass privacy controls.

The Windows and macOS elevated paths above are design criteria, not shipped
features. Test native builds separately from physical device reads, using a
standard account, and cover denial, cancellation, unavailable services, stale
results after selection changes, and unchanged permissions.
