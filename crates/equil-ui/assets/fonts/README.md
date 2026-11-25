# Embedded fonts

Compiled into the launcher with `include_bytes!` (`src/assets.rs`). Both are
licensed under the SIL Open Font License 1.1; the notices are in `OFL.txt`.

| Font | Version | Files | Source |
| --- | --- | --- | --- |
| Inter | 4.1 | Light, Regular, Medium, SemiBold (static TTF) | https://github.com/rsms/inter/releases/tag/v4.1 (`Inter-4.1.zip`, `extras/ttf/`) |
| JetBrains Mono | 2.304 | Regular (static TTF) | https://github.com/JetBrains/JetBrainsMono/releases/tag/v2.304 (`JetBrainsMono-2.304.zip`, `fonts/ttf/`) |

Archive SHA-256:

- `Inter-4.1.zip` `9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e`
- `JetBrainsMono-2.304.zip` `6f6376c6ed2960ea8a963cd7387ec9d76e3f629125bc33d1fdcd7eb7012f7bbf`

## Subsetting

Each file is subset to Latin, Latin-1, Latin Extended-A, Cyrillic, general
punctuation, `№` and arrows. The features kern, tnum, liga, calt, locl, ccmp,
mark and mkmk are kept. fonttools 4.69.0 in a temporary venv:

```sh
pyftsubset <source>.ttf \
  --unicodes="U+0020-007E,U+00A0-00FF,U+0100-017F,U+0400-04FF,U+2000-206F,U+2116,U+2190-21FF" \
  --layout-features="kern,tnum,liga,calt,locl,ccmp,mark,mkmk" \
  --name-IDs='*' \
  --output-file=<name>.ttf
```
