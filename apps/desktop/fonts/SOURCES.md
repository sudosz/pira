# Bundled typefaces

These unmodified static TTF faces provide Regular (400), Medium (500), SemiBold
(600), and Bold (700) on backends that match discrete faces, including GPUI’s
Linux renderer. Each family remains under the accompanying SIL Open Font License.

- [Inter v4.1](https://github.com/rsms/inter/releases/tag/v4.1), from
  `extras/ttf/` in the official `Inter-4.1.zip` archive
  (SHA-256 `9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e`).
- [JetBrains Mono v2.304](https://github.com/JetBrains/JetBrainsMono/releases/tag/v2.304), from
  `fonts/ttf/` in the official `JetBrainsMono-2.304.zip` archive
  (SHA-256 `6f6376c6ed2960ea8a963cd7387ec9d76e3f629125bc33d1fdcd7eb7012f7bbf`), for numeric values and paths.
- [Vazirmatn v33.003](https://github.com/rastikerdar/vazirmatn/tree/v33.003/fonts/ttf),
  the full static faces, used as the Persian fallback. Use the full family
  rather than the Non-Latin variant: GPUI’s Linux text system requires fallback
  faces to have a Latin `m` glyph before putting the family in its preferred
  fallback chain. Inter remains the primary UI family; JetBrains Mono also uses
  this fallback.

SHA-256:

- `Inter-Bold.ttf`: `288316099b1e0a47a4716d159098005eef7c0066921f34e3200393dbdb01947f`
- `Inter-Medium.ttf`: `97ad806f526e41546d46365bb3a393145f75b7b1568913db74549ad8b8dba872`
- `Inter-Regular.ttf`: `40d692fce188e4471e2b3cba937be967878f631ad3ebbbdcd587687c7ebe0c82`
- `Inter-SemiBold.ttf`: `78a843fade9d4612a5567302fb595b56976eb5fcebf4fea5a5912d638bafcde3`
- `JetBrainsMono-Bold.ttf`: `5590990c82e097397517f275f430af4546e1c45cff408bde4255dad142479dcb`
- `JetBrainsMono-Medium.ttf`: `31c92d01a8a08528b718a43addf0ad3df0af2ca4b7b3290a452f70f358e14d3d`
- `JetBrainsMono-Regular.ttf`: `a0bf60ef0f83c5ed4d7a75d45838548b1f6873372dfac88f71804491898d138f`
- `JetBrainsMono-SemiBold.ttf`: `1b3bfa1ed5665a4ce3f9feb68d2d4e40e70bf8b4b7d9a3edd418f321b4e166a0`
- `Vazirmatn-Bold.ttf`: `f635fdbea28f265de395ba83b4b1570dcf2f58d13c65469e61903b1c2d2ae723`
- `Vazirmatn-Medium.ttf`: `b986623e4ddef10755e04be39f8ea7bcb1dc08bfe8dd0aa6af395736f256ad4a`
- `Vazirmatn-Regular.ttf`: `b69fd4c680b8f3f225feabcc655a2c585d97627b8f5f5c0f9985e894069f3a56`
- `Vazirmatn-SemiBold.ttf`: `3f239d8364c14ee32c46b6839fa197c28958358b82a9673d2c6acc8506d78bc5`
