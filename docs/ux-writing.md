# Interface language

Use direct, sentence-case labels that say what happens. Prefer an action and
its object rather than generic confirmation labels. Keep existing safety
reviews and explicit consent even where an action may be reversible.

| Term | Meaning in Pira |
| --- | --- |
| **Scan** | Read a selected folder and build an index. A partial scan does not establish the contents of unread locations. |
| **Indexed file / indexed total** | An observation in the current or saved snapshot, not a guarantee about the filesystem now. |
| **Logical size** | File-content length represented by an index entry. Do not present it as reclaimable space. |
| **Review** | Inspect the proposed scope, identity and effect before any action that could change user data. |
| **Remove** | Remove an item from a selection or local list; it does not imply erasing data. |
| **Move to Trash** | Move an eligible local file to system Trash after review. This is not permanent deletion or immediate space reclamation. |
| **Delete permanently** | Irreversible deletion after the exact file review and explicit typed confirmation. Do not shorten this to a generic “Confirm”. |
| **Bookmark** | A saved local reference for a remote host. Removing a bookmark does not change the remote server or connection files. |
| **Verify** | Check the stated evidence only. It does not repair a file or device, or establish a broader guarantee. |

**Controls.** Start with an action verb. Aim for 1–4 words and at most 24
characters for visible buttons. Keep details in nearby copy and accessible
names, not a paragraph on the button. Use **Review** for a non-destructive
review and **Clear filter** to leave a filtered view. Keep **Delete permanently**
and **Move to Trash** explicit: those are distinct operations. Use sentence-case
labels, consistent nouns, numerals, and brief descriptions of live work.

**Errors and empty results.** Describe what failed or what did not match, then
give an available next step. Preserve useful technical details separately
after plain-language guidance. Expose an indexed-search empty state to assistive technologies. Never suggest repeating a mutation whose
outcome is uncertain; point to its recovery receipt instead. Do not imply a
candidate is safe to remove simply because it appears in a cleanup list.

**Destructive reviews.** Name the reviewed item, keep its full path available,
state the consequence and whether recovery is possible, and use the same
specific verb on the action. If a compact heading abbreviates a long name,
retain the full accessible name and exact reviewed path. An ellipsis on a
button indicates an additional review or picker before the action itself.

Adapted to Pira's native Rust/GPUI interface from the principles in
[UX writing by Batuhan Karasakal](https://itsbatu.com/skills/ux-writing).

**First run.** Show a single primary **Scan folder** action and a secondary
**Try sample** action. The example is static and never scans automatically;
its next step opens the usual folder picker only when explicitly chosen.
Prefer plain-language introductions to logical sizes, then present the
technical distinction and never imply that a suggestion establishes safety.

**Typography and feedback.** Use bundled IBM Plex Sans for interface labels,
Geist Mono for data and paths, and Vazirmatn for Persian fallback. Preserve
original paths for all operations and clipboard text, isolate mixed-direction
labels, and keep conventional extensions visible when truncating long or
mixed-script names. The visual label is never an input to a file operation.
A first toolbar tooltip waits 400 ms; sibling tooltips switch without
restarting entry animation, then reset after a 220 ms exit grace period.
Focus and accessible descriptions remain available without hover. Native
motion uses a short bounded, critically damped easing, final hitboxes, and
the existing reduced-motion preference. No repeating idle animations.

Layout and motion principles informed by [Uxdamini skills](https://uxdamini-skills.pages.dev),
[D3 motion](https://d3motion.pro/assets/skills/d3motion-pro/SKILL.md),
and the selective Persian typography and wording checks in
[Persian Writing](https://github.com/ali2000hos/persian-writing).
