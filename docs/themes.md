# Themes

## Make one

In **Settings, Look**, press **Make a theme**. It starts as a copy of the one you have on. The editor opens over the real
page, so you see every change as you make it.

- **Pick on the page**: click anything (a card, the menu, a button) and its options open.
- What you don't touch stays as in the theme it comes from. **Reset** takes any option back to that.
- The sun and the moon switch between the light and the dark colors. A theme has both.
- **Undo** and **Redo** go back up to 80 steps. Everything is saved as you go.
- Drag the editor by its top if it covers what you want to see.

| Section | What it changes |
|---|---|
| Palettes | All the main colors at once, to start from somewhere |
| Background | One color, gradient, dots, grid, stripes or your picture |
| Cards, Buttons, Fields, Windows | Color, corners, border, shadow, opacity and blur |
| Menu | Any side of the screen, floating or the whole side, with icons, names or both |
| Icons | Shape, size, shadow |
| Text | Letters, size, thickness, case |
| Machine usage | Rings, orbs, console, LED meter, dial, columns, pie or blocks |
| Search | In the middle, start menu, a line at the top, whole screen or on one side |
| Messages | Where they appear |
| Animations | How pages, icons and windows arrive, how long they take, how they feel, and what happens under the mouse |
| Home | Move, stretch, add and remove panels |
| CSS | Anything else |

## Share one

**Export** saves the theme as a `.siurell.json` file, and **Import** adds one. The file has the panels of Home but
not what is written in them: no notes, no services.

A theme can't bring programs. It may bring CSS, which can change or hide anything on the page, but the security policy
doesn't let it load anything from outside. You can read it in the CSS section before you keep it.

## Your own CSS

It is normal CSS, without a language of its own to learn. It's added last and it wins over the theme, so a plain selector
is enough:

```css
.clock { color: tomato }
.panel-weather { rotate: -2deg }

/* The variables of the theme */
:root { --radius: 2px }

@keyframes float { 50% { translate: 0 -6px } }
.launcher li { animation: float 4s infinite }
```

| Selector | What |
|---|---|
| `.topbar`, `.palette-button` | The menu, and the search button in it |
| `.card`, `.panel-clock`, `.panel-weather`… | The cards, and each panel of Home |
| `.launcher`, `.service-icon`, `.tile-name` | The services in Home |
| `.gauge`, `.usage` | The use of a machine: drawing and numbers |
| `dialog`, `.menu`, `.palette` | Windows, the right-click menu and search |
| `.side`, `.page` | The column on the left, and the page |
| `.toast` | The messages |

| Variable | What |
|---|---|
| `--bg`, `--raised`, `--ink`, `--soft`, `--line` | Background, cards, text, quiet text and lines |
| `--accent`, `--on-accent` | The main color, and the text over it |
| `--live`, `--warn` | Working, and with problems |
| `--cpu`, `--ram`, `--disk` | The machines |
| `--radius` | Corners |

## The file

```json
{
  "format": "siurell-theme-1",
  "theme": {
    "name": "Sea",
    "base": "cupertino",
    "style": {
      "light": { "bg": "#dcebf0", "accent": "#00738f" },
      "dark": { "bg": "#0c2b3a", "accent": "#7fd4e8" },
      "back": { "kind": "gradient", "angle": 160 },
      "shapes": { "card": { "radius": 8, "shadow": "soft" } },
      "menu": { "edge": "left", "align": "center", "labels": "icons", "floating": true },
      "motion": { "enter": "rise", "feel": "bouncy", "time": 500 }
    },
    "css": ""
  }
}
```

Only `name` and `base` are needed. Every option and its limits are in
[`crates/shared/src/theme.rs`](../crates/shared/src/theme.rs). Colors are always `#rrggbb`.
