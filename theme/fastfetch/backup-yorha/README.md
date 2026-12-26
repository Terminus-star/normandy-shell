# Backup of the YoRHa fastfetch setup (2026-11-20)

Byte-identical copies (checked with sha256sum) of the two files that made up fastfetch's setup before normandy-me1:

| File here | Original path | sha256 |
|---|---|---|
| `config.jsonc` | `~/.config/fastfetch/config.jsonc` | `46541ccea8bee4bafff32658ade0db1204874fe8224f38236d74e629c6cfaff9` |
| `yorha-02-ascii-art.txt` | `~/.config/fastfetch/yorha-02-ascii-art.txt` | `80671e610ee446b6c0712e16b03536cf00044ba86fc5d9026e53c58c895b7e7e` |

`config.jsonc` points at the logo by its absolute original path, so restore both files to `~/.config/fastfetch/`:

```
cp theme/fastfetch/backup-yorha/config.jsonc ~/.config/fastfetch/config.jsonc
cp theme/fastfetch/backup-yorha/yorha-02-ascii-art.txt ~/.config/fastfetch/yorha-02-ascii-art.txt
```
(run from the project directory)
