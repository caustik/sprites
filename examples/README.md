# Making a sprite pack

A pack is a JSON definition and the files it refers to. The [Library](../README.md#library) lists `.spr` characters. A `.spi` usually plays a short effect when another sprite disappears. You can open either file directly.

## Try the examples

These are the original sheets for the built-in **Pip & friends** collection. [Pip's sheet](pip.png) uses 40 × 35 pixel cells. The top row shows him standing, the middle row walking and the bottom row jumping.

If you share a pack using this artwork, include the [artist credit and CC BY 4.0 link](../LICENSE-ART) and describe your changes. Each example shows how to include [credits](#giving-credit) in the pack itself.

![Pip standing, walking and jumping](pip.png)

The [character gallery](friends/README.md) pairs each additional companion with a single matching PNG sheet. Keep both files together. The bottom row of each sheet plays when you say goodbye.

[The second sheet](lights.png) holds Glint, Wisp and the rising heart, one animation per row.

![Glint twinkling, Wisp flying and a heart rising](lights.png)

| Definition | Files to keep beside it | What to look for |
| --- | --- | --- |
| [pip.spr](pip.spr) | `pip.png`, `wish.spi`, `lights.png` | Pip flips the same frames to face left. Double-click him to see the heart. |
| [glint.spr](glint.spr) | `lights.png`, `wish.spi` | Pip has the `isCollector` flag. Glint has `isItem`, so Pip can collect the star. |
| [wisp.spr](wisp.spr) | `lights.png` | The `fly` action lets Wisp hover. |
| [wish.spi](wish.spi) | `lights.png` | The heart plays once and closes itself. |

Each `uri` is relative to the definition that contains it. A child in `effects/wish.spi` would look for `lights.png` inside `effects`. Use files in the same folder or its subfolders. Sprites loads the whole family up front, so even a missing farewell effect can keep a character from opening.

## Make a new character

Try making a star that can fly away from Pip. Copy [lights.png](lights.png) to a new folder and save this as `twinkle.spr` beside it.

```json
{
    "SPRITE_META_DATA": { "actions": ["fly"] },
    "SPRITE_STATE_DEFAULT": {
        "uri": "lights.png", "cropW": "32", "cropH": "32",
        "isChain": "1", "frameDelay": "120"
    },
    "SPRITE_STATE_DEFAULT_0": { "cropX": "0" },
    "SPRITE_STATE_DEFAULT_1": { "cropX": "96" }
}
```

Drop `twinkle.spr` onto the library to try it. The star alternates between the first and fourth frames of Glint's animation. Pip can't collect it because it has no `isItem` flag. Drop the whole folder onto the library to keep it as a collection.

To use your own artwork, draw two poses side by side on a transparent 64 × 32 sheet. Save it beside the definition, change `uri` to its filename and set the second `cropX` to `"32"`.

State fields use strings. Number the frames from zero without gaps. Each frame inherits from its chain head, which in turn inherits from `SPRITE_STATE_DEFAULT`. The crop coordinates are pixels and the delay is in milliseconds. Sheets can be PNG, GIF or BMP. An animated GIF supplies its own frame delays.

Artwork appears at native size. An explicit integer `sizeMultiplier` such as `"2"` repeats each pixel in a square. Legacy ratios that would shrink the artwork or produce fractional pixels use native size.

## Poses and movement

Characters choose a pose from their direction, speed, and contact with the ground. Airborne characters use their jump or flight animation when available. Missing running poses use walking. A pack opts into autonomous movement with `"actions": ["walk"]` or `["fly"]` in `SPRITE_META_DATA`. The `disableJump` flag keeps walkers on foot. Packs with the `disablePhysics` flag stay where you put them.

Put `"walkMultiplier": "0.5"` in the default state for a slow walker, or try `"2"` for a lively one. A pose can override that pace. The multiplier changes walking speed under keyboard control and while roaming. It leaves the artwork, animation delays and flight speed alone.

You can add a `personality` string to `SPRITE_META_DATA`, alongside `actions`. Try `"personality": "curious"` on a walker.

| Personality | What to watch for |
| --- | --- |
| `curious` | A walker takes a short run after a nearby flyer. |
| `sleepy` | Longer rests between walks or flights give idle animations time to play. Walkers linger beside a neighbour. |
| `bouncy` | Walkers rest less and jump more often. A resting jumper may spring up when another sprite lands on top. |

Leave the field out for ordinary roaming. Unknown values work the same way. Walkers can still turn to face each other or watch a visitor arrive. A jumper can pause at the end of a window before leaping. Encounters use normal downward gravity, respect `disableJump` and need no additional artwork.

Use `--state` to preview an animation in place until you drag the character. Click a preview to cycle standing and walking poses. Choose `default` or add `-left` or `-right` to `stand`, `walk`, `run`, `fly`, `jump`, or `destroy`.

## Collision shapes

By default, each frame's nontransparent pixels determine contact with other sprites, including pickups. Holes stay open. Windows, taskbars and solid display edges use the fitted canvas shared by all poses.

Keep a walker's planted foot on the bottom row of the fitted canvas. A jump that extends lower can leave a gap under every step. [Tumble](friends/Tumble.spr) uses `"offsY": "1"` in the default state to move his paws down one pixel and `"offsY": "0"` on both jumps to keep his spin in place.

To use the same collision boxes for other sprites and terrain in every pose, add `fixtures` to `SPRITE_STATE_DEFAULT`. Each rectangle uses string values for `x`, `y`, `w` and `h`. Measure from the top left of the fitted canvas in source pixels. Width and height must be positive. The pack's whole-number enlargement applies to the rectangles too. They stay in place when the artwork flips.

Align the bottom of a box with the planted feet if a jump extends lower. Each box touches a window separately, so a narrow ledge can fit between two boxes. Wrapping still waits for the entire canvas to leave the screen.

```json
{ "fixtures": [{ "x": "2", "y": "1", "w": "12", "h": "15" }] }
```

## Final animations and effects

A double-click or collection plays the matching `DESTROY` pose once. `doFadeOut` fades the final frames. When playback ends, entries in `SPRITE_META_DATA.spawn` open at the parent's position plus their signed `spawnX` and `spawnY` offsets. A child can finish on its own with `autoClose`. A `spawnExplode` value of `"1"` pushes nearby sprites away and triggers the farewell of those with the `death` action.

For a one-shot chain, set `"autoClose": "1"` on its head or final frame. Setting `"usePrevious": "1"` keeps the animation that was already playing when the character entered that pose.

The loader accepts up to 2 MiB per definition and 32 MiB per sheet. One pack can have 64 definitions including the root, with at most eight levels of children. They share the image budgets. Recursive references and gaps in a numbered chain fail the load. After repairing a file, use **Refresh** in the library to check the folder again.

## Giving credit

Add a `credits` array to `SPRITE_META_DATA` in a `.spr` or `.spi` file. Each entry can include a description, a URL or both. For example, a pack can credit the artist and the person who assembled the animation separately.

```json
{
    "credits": [
        { "description": "Artwork by Example Studio", "url": "https://example.org/art" },
        { "description": "Animation by Example Studio" }
    ]
}
```

Credits appear in the order you list them. The link menu offers up to 32 distinct HTTP or HTTPS addresses. Other addresses remain available to copy.
