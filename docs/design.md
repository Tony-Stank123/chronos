# Design

Chronos is a tool people open dozens of times a day, for a few seconds each. The interface should be fast to read and then get out of the way. These notes are the rules the drawing code follows; the values live in [`src/ui/theme.rs`](../src/ui/theme.rs).

## Principles

1. **Content first.** The result you want is the loudest thing on screen. Chrome is quiet.
2. **One accent, used for meaning.** It marks the primary action, the current tab, switches that are on and matched text. It is never decoration.
3. **One type family.** Segoe UI Variable, with Segoe Fluent Icons for symbols. Weight and tone make the hierarchy, not extra sizes or colours.
4. **Motion explains a change.** Selection, tabs, menus and window tiles move so you can follow them. Nothing moves while you are not doing anything.
5. **Keyboard and mouse are equals.** Every action shows its key, and every key has something to click.
6. **Empty states teach.** A blank screen says what to type next.

## Tokens

| Role | Value |
|---|---|
| Surface | `#16181B` |
| Raised (menus, dialogs) | `#1F2226` |
| Sunken (footer) | `#101214` |
| Text, primary / secondary / tertiary | `#ECEEF1` / `#AAB1BA` / `#868E98` |
| Danger / warning | `#FF7A70` / `#E3AE55` |
| Hover / selected / divider / edge | white at 4% / 7.5% / 7.5% / 12% |
| Corner radius: panel / popover / row / keycap | 12 / 10 / 7 / 4 |

Accents: blue `#6BA4FF` (default), teal `#3FC4B2`, amber `#E5A94D`, rose `#F08299`, graphite `#C7CDD6`, or the Windows accent, lightened until it is readable.

Every text colour and accent has at least 4.5:1 contrast on both surfaces. A unit test enforces it.

## Type

| Use | Size | Weight |
|---|---|---|
| Search field | 18 | regular |
| Calculated answer | 22 | semibold |
| Result title | 13.5 | regular, semibold for commands |
| Body, labels, buttons | 12 | regular or semibold |
| Secondary detail | 11.5 | regular |
| Measurements inside the screen preview | 10 | regular |

## Motion

- Springs are critically damped: they arrive quickly and never bounce.
- The panel fades in over 120 ms and rises 7 px over 180 ms.
- The Windows "show animations" setting and the in-app switch both turn motion off.
- The animation timer stops when everything has settled. The only idle activity is the caret blink, which stops after 14 seconds without input.

## The screen preview

A command shows a miniature of your monitor, at its real aspect ratio, with a tile for each window, the app's icon and the size it will have in pixels. It answers "what will happen if I press Enter?" before you press it. This is the one place the interface draws a picture, because here a picture says more than the sentence you typed.

## Avoid

- Gradients, glows and coloured shadows
- Particles, confetti and looping decoration
- Coloured stripes down the side of cards
- Small capitals "eyebrow" labels above headings
- A second accent colour
- Icons added only to fill space

## Credit

The review of this design used the guidance in [Impeccable](https://github.com/pbakaus/impeccable) by Paul Bakaus.
