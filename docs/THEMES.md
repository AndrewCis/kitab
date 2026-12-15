# Your own themes

Kitab lists theme files of your own in **Settings › Appearance**, after the
built-in themes. Press **Open folder** there to open the themes folder (Kitab
makes it, with a sample to copy). Add or change a file, then press **Reload**.

The themes folder is `themes` in Kitab's data folder:

| System | Folder |
|---|---|
| Windows | `%APPDATA%\t21\Kitab\themes` |
| macOS | `~/Library/Application Support/dev.t21.kitab/themes` |
| Linux | `$XDG_DATA_HOME/kitab/themes` (usually `~/.local/share/kitab/themes`) |
| Portable | `data\themes` next to `kitab.exe` |

## The file

One theme per `.json` file. The file name is the theme's id, so use letters,
digits, `-` and `_` only (`solarized-dark.json`). Only `appearance` is
required. Every colour you leave out comes from `base`:

```json
{
  "name": "Solarized Dark",
  "appearance": "dark",
  "base": "nord",
  "colors": {
    "bg": "#002B36",
    "panel": "#00252F",
    "desk": "#00212B",
    "raised": "#073642",
    "text": "#EEE8D5",
    "read": "#E4DDC8",
    "accent": "#B58900"
  }
}
```

| Key | Value |
|---|---|
| `name` | Shown on the card. Defaults to the file name. |
| `appearance` | `"dark"` or `"light"`: which slot it fills when Kitab matches the system's mode. Required. |
| `base` | The built-in theme for anything you leave out: `dark`, `gray`, `light`, `paper`, `sand`, `linen`, `nord`, `noctua`, `vampire` or `ink`. Defaults to `dark` or `light`, matching `appearance`. |
| `colors` | Any of the 18 colours below. |
| `depth` | Optional shadows, in the built-in files' form (`assets/themes/*.json`). If you give it, give all five lists (`elev`, `well`, `float`, `modal`, `sheet`). Each list has at most 8 shadows, and each value is within ±200. |

Colours take `#RGB`, `#RRGGBB`, `#RRGGBBAA` or `rgba(r,g,b,a)`.

## The 18 colours

| Colour | What it colours |
|---|---|
| `bg` | The window and the chrome, and the reading surface unless you give `page` |
| `page` | The reflowed reading surface: Markdown, EPUB and other books, and PDFs under Page colour › Theme. Leave it out and it is `bg` (or, with no `bg` either, the base's) |
| `panel` | The sidebar, the Settings rail and wells |
| `desk` | Behind PDF and comic pages |
| `raised` | Raised controls, the active tab, menus and cards |
| `hover` | Hover fills and well fills |
| `line` | Every hairline |
| `text` | Primary text |
| `read` | Reading body text (a little softer than `text`) |
| `muted` | Secondary text and idle icons |
| `faint` | Meta text, counts and hints |
| `ring` | Unread rings, disabled glyphs and ticks |
| `accent` | Selection, progress, the focus ring and switches (Settings › Accent can still override it) |
| `highlight` | The default highlight behind text |
| `ok` | Finished, a valid signature |
| `warn` | Signer unknown, changed after signing |
| `bad` | Errors and destructive actions |
| `scrim` | Behind dialogs (use some transparency) |

DESIGN.md § Colour lists each built-in theme's values, and the contrast its
themes keep: `text` and `read` at least 7:1 on `bg`, `muted` and `faint` at
least 4.5:1. Kitab doesn't enforce contrast on your own themes, so check them.

`page` changes the surface, not the text on it: Markdown's headings, code and
diagrams keep the theme's other colours. Keep `page` on the same side as `bg`
(a dark page for a dark theme, a light one for a light theme), a shade apart.

## When a file is wrong

Kitab never loads a file it can't use. Settings › Appearance names the file and
the problem in red under **Your own themes**, for example:

```
ocean.json: token `accent` has an invalid colour `blue-ish`
```

An unknown key is an error too, so a misspelt colour name doesn't go unnoticed.
If the theme you were using goes missing or breaks, Kitab starts in Dark.
