# This fork

`Thorsten42/benilla` is a fork of [benilla-dev/benilla](https://github.com/benilla-dev/benilla),
the from-scratch World of Warcraft 1.12.1 client. The fork's goal is a client that plays
**Turtle WoW 1.18.1** well, with HD art packs and with the addons that need the ClassicAPI and
Nampower client mods (pfUI above all).

Everything of ours is on two branches, and `main` mirrors upstream. `tortoise_version` is rebased
onto upstream `main` at every sync. `tortoise-next`, this one, carries the same commits on a newer
base: benilla on Bevy's main branch (`bevy-next`). Commit hashes change with each rebase; the commit
subjects below stay. (Until 2026-12-30 AMD FSR 3 upscaling and frame generation stood between the
two. They are the branches `fsr-upscaling` and `fsr-frame-generation` still, on the base of
2026-12-29; on the maintainer's laptop neither made the game faster.)

This file lists what the fork adds, by commit prefix. State: 2027-01-02, 81 commits on top of
`bevy-next`.

## The prefixes

| Prefix | What it marks | Commits | Goes upstream? |
| --- | --- | --- | --- |
| `[benilla issue #N]` | benilla differs from the real 1.12.1 client; reported upstream as that issue | 14 | Yes, dropped here once upstream fixes it |
| `[benilla PR #N]` | The same, open upstream as that pull request | 0 | Yes, dropped here once it is merged |
| `[benilla fix]` | The same, not reported upstream yet | 4 | Yes, once reported |
| `tortoise:` | Turtle-only behaviour (protocol, races, Turtle's FrameXML and data, server quirks) and options the original client does not have | 48 | No |
| `hd:` | Fixes for HD art packs (larger textures, HD skins) | 4 | No |
| `[1.12.1 bug]` | A bug the original 1.12.1 client has too, fixed here | 0 | Yes, as a written deviation from the original |
| `tests:`, `probe:` | Test and probe helpers, and the fork's workflow on GitHub | 7 | No |
| `classicapi:` | The ClassicAPI layer: the Lua API and CVars of the ClassicAPI client mod, rebuilt in Rust | 3 | No |
| `nampower:` | The Nampower layer: the spell queue, its events, records and Lua functions | 1 | No |

## The order on the branch, and how to take a part of it

The commits sit in the table's order, one block after the other:

1. the fixes on their way upstream (`[benilla issue #N]`, `[benilla PR #N]`, `[benilla fix]`),
2. `tortoise:`,
3. `hd:`,
4. `[1.12.1 bug]`,
5. the test and probe helpers,
6. the addon layer: a `classicapi:` commit, a `nampower:` commit, then the layer's later steps.

Blocks 1 to 5 are the **base**: a Turtle client with no addon layer. A new base commit goes into
its block, never after the layer. Experimental work lives in a branch of its own on top and
is not part of this one (the far view: `far-next`).

To build on a part, branch at the end of a block. The base without the layer:

```bash
git switch -c my-turtle-client \
  "$(git log -1 --format=%H --fixed-strings --grep='classicapi: the ClassicAPI layer' tortoise-next)^"
```

The same works for an earlier block with the subject of the first commit after it.

What is built and tested: the branch tip before every push, on the maintainer's machine, in the
plain build and with `--features pfui-turtle,nampower`, with a live interface check. After a
push the workflow `Fork stages` (`.github/workflows/fork-stages.yml`) builds the stages on
GitHub: the end of the base alone (fmt, clippy, tests), the `classicapi:` commit with
`pfui-turtle`, and the tip in both builds. A cut inside the base is not tested as such.

To list one group yourself:

```bash
git log --oneline --reverse bevy-next..tortoise-next \
  --fixed-strings --grep='[1.12.1 bug]'
```

(Swap the prefix in `--grep`.)

## The branch `far-next`

An extra branch on top of `tortoise-next` for a view past the far-clip wall and for the picture:
mist, lamps, sunbeams, water, thunderstorms, wind in the grass, and cloud round the highest
mountains. Each has an option, all are off by default, and the picture is then unchanged; the
Graphics Style row sets them together. (`tortoise_far_view` is the older form on Bevy 0.18.1, as
far as the small clouds in the mist.)

- tortoise: a far-data crate and its picture tool, for a far view from the installed terrain
- tortoise: a Cliff Detail option lays the ground textures on cliffs from the side
- tortoise: a Horizon Distance option draws the land and the sea past Terrain Distance
- tortoise: a far view shows its landmarks, the map's largest models and buildings
- tortoise: a far view's landmarks burn past the wall
- tortoise: a far city keeps its walls' textures and shows one cathedral at a time
- tortoise: one fog function for every world shader
- tortoise: a far view shades no pixel the land before it hides
- tortoise: a Mist option lays mist on the land in place of the outdoor fog
- tortoise: under the mist the evening's light comes from the setting sun
- tortoise: from a hill the mist lies on the land below, not in the air between
- tortoise: the far view ends at one range from the eye, at the picture's sides too
- tortoise: the options name the mist Fog, and 1.12's fog Classic Fog Distance
- tortoise: a ghost keeps the death light's own fog
- tortoise: banks drift through the mist, so a view opens and closes again
- tortoise: in fine weather the mist clears for a while, and in rain nothing opens
- tortoise: the near mist sets in softly, so what stands close keeps its colours
- tortoise: a player's own light tables can light the world, the Light Tables option
- tortoise: heavy rain thunders, the Thunderstorms option
- tortoise: a strike's channel is drawn in the sky, where it fell
- tortoise: a thunder is muffled under a roof
- tortoise: small clouds drift through the mist, and windows open between them
- tortoise: an effect's motion ends at the wall its picture ends at
- tortoise: the skinned motion pass counts the mist's rows of the light buffer
- tortoise: lamps light the ground and the walls round them, the Lamp Light option
- tortoise: the low sun's light falls in beams past what stands before it, the Sunbeams option
- tortoise: a lamp wears a halo, larger and brighter in mist
- tortoise: a fire's light wavers, on the ground and in its halo
- tortoise: by night the mist takes the scene's fog colour and stands higher before the sky
- tortoise: Lamp Light darkens the night, so the lamps stand out
- tortoise: the mist's small clouds are fainter by night
- tortoise: waves on the water, mirror images and shore foam (waterDetail)
- tortoise: a Graphics Style row, a Water Detail row, and a slider's value in its tooltip
- tortoise: the water's waves keep to what a pixel shows, so a small Render Scale draws no hard lines
- tortoise: sunbeams no longer run a bright sky out to white, and their edges are soft
- tortoise: Turtle's Environment Detail row reads and sets the detail stop
- tortoise: the rounded wave crests keep more of their ripple
- tortoise: /spot prints where the character stands and faces, for a picture of the same view
- tortoise: the water's foam is torn flecks at sea and a thin line at the shore
- tortoise: the mist drifts slowly in fine weather and fast in a storm's wind
- tortoise: a moon that has set lights no mist, and water keeps no sun's glitter by night
- tortoise: at a low sun the mist takes the colour of the sky over the horizon
- tortoise: with Lamp Light on, a building's own torches are lamps
- tortoise: the debug panel copies the camera's view as a /spot line
- tortoise: a storm's wind drives faint wisps through the mist
- tortoise: seas of cloud lie round the highest peaks, behind the Mountain Clouds option
- tortoise: near and far water meet without a line, and shoals shelve softly
- tortoise: a bear or a cat has faded before the camera enters it
- tortoise: clouds travel along Hyjal's lower range and melt away at times
- [benilla PR #3236] A cloud keeps its model's fade while it drains past the model
- tortoise: far ground fills in where no detailed tile is loaded before the wall
- tortoise: on a flight the mist's small clouds even out, so it no longer races
- tortoise: a cave's haze goes by the room the player is in, not by the camera
- tortoise: the near sea lies flat where the far sea takes over
- tortoise: a storm's mountain clouds take the grey of the air round them
- tortoise: gusts go through the ground cover, the Wind in the Grass option
- tortoise: the mist carries a lamp's light, and a campfire's and lava's, to the eye

The new crate `benilla-farview` reads the installed map tiles and model files alone; nothing is added
to the install.

## Building

- Plain build, no layer: `cargo build --release -p benilla`
- With the ClassicAPI and Nampower layers, the build that runs pfUI:
  `cargo build --release -p benilla --features pfui-turtle,nampower`

All `classicapi:` and `nampower:` code sits behind those two features. The plain build contains
only the base.

## `tortoise:` (48)

- tortoise: log in to Turtle-derived realms by negotiating the realmd build
- tortoise: options window: seat OptionsFrameSliders when the chain has none
- tortoise: see a proof-stage version refusal; send Turtle's challengeMask on create
- tortoise: create the ships a Turtle core sends without a pose
- tortoise: a script warning reaches the terminal once
- tortoise: the game menu adapter survives Turtle's menu
- tortoise: the creatable races are the data's, so Goblin and High Elf get dials
- tortoise: a Turtle-derived FrameXML keeps its own game menu
- tortoise: GetAuctionSellItemInfo also returns maxStack and the link
- tortoise: macros: an icon named by file, for the Capybara macro UI
- tortoise: a High Elf is Humanoid, so Polymorph and Sap take one
- tortoise: chat goes out in the race's ChrRaces.BaseLanguage, so a Goblin is heard
- tortoise: placements key by what they are, so Turtle's reused uniqueIds both draw
- tortoise: a map with no Map.dbc row does not hold the loading cover
- tortoise: an unknown sound kit id is reported once, not every loop
- tortoise: Turtle_General and Turtle_GroupUI load off the archives, always on
- tortoise: a junk creature-skin name still draws the display's skin
- tortoise: read Turtle's encrypted MPQ files, so its listfiles name its icons
- tortoise: the Goblin's booth and preview batches follow their Stand alpha
- tortoise: the in-game GetBuildInfo answers 1.18.1, 7272, as Turtle's client does
- tortoise: Turtle's challenge modes reach the character create
- tortoise: an unranked player's Turtle title shows under the name
- tortoise: Turtle's arena leftovers get the names its FrameXML indexes
- tortoise: an inn's rest is re-claimed when a Turtle core drops it at once
- tortoise: a player body waits at most 3 s for its equipment
- tortoise: a border thinner than a device pixel is drawn, as the Turtle client does
- tortoise: a gossip menu of more than 15 options reads whole, as Turtle's client does
- tortoise: Turtle's flagged skin rows are the extra player skin colours
- tortoise: a model's SetUnit takes a display id, as Turtle's shop calls it
- tortoise: the stable window has Turtle's four slots, not 1.12.1's two
- tortoise: Turtle's Ogg Vorbis spell sounds decode
- tortoise: the create probes read a race's file string from ChrRaces.dbc
- tortoise: Keep one placement for duplicate Turtle map overlays
- tortoise: Restore the lower tiles of two Turtle world map overlays
- tortoise: register Turtle's ShowVKeyCastbar CVar
- tortoise: an HD Patches option switches the lettered patch archives off and on
- tortoise: Dirk of the Beast's area models draw flat, not draped on the terrain
- tortoise: the frame's deband dither is on, under a skyDither CVar
- tortoise: view, fog and environment distance past the original's, each with a slider
- tortoise: FORK.md lists what the fork adds, by commit prefix
- tortoise: align GetAuctionSellItemInfo empty and uncached maxStack/link with 1.18.1
- tortoise: seat arriving spawns slightly below walkable floor after settle hold
- tortoise: Turtle's options window takes benilla's settings as rows
- tortoise: a re-saved tile's copy of a doubled placement joins it
- tortoise: an indoor map tile padded to a square is cut back to its room's size
- tortoise: overhead names stay sharp near the camera
- tortoise: a damage shield's number floats in spell gold
- tortoise: a macro's body holds 512 characters

## `hd:` (4)

- hd: the body composite scales its tiles to an HD skin and resamples layers of another scale
- hd: a stage past the texture-unit table reads its own UV set, as the Turtle client does
- hd: a BLP interface texture of 1024 and more draws, as the Turtle client does
- hd: the body composite's deviation names its reason

## `[benilla issue #N]` (14)

- [benilla issue #2258] Body skin: a colour with no CharSections row composites on colour 0
- [benilla issue #1401] An exterior WMO group draws without its vertex colours
- [benilla issue #3104] Re-measure UI text under the text engine's DPI after a DPI change
- [benilla issue #3105] Read the roll window's hover through the lent host
- [benilla issue #3114] Send trade enchants before clearing the local cast
- [benilla issue #3107] An EditBox's selection quads and caret answer "Solid Texture"
- [benilla issue #3106] Keep item links sendable when shift-clicked in chat
- [benilla issue #3109] Fire a model event key only in the sequence its range names
- [benilla issue #3110] A spell effect model's events fire only $SND at its host unit
- [benilla issue #3110] A spell effect model's $HIT flinches its host unit
- [benilla issue #3112] Drop the active player tag from fading objects
- [benilla issue #3113] Restore random suffix bonuses in Inspect tooltips
- [benilla issue #3108] Name by-name candidates by their descriptor entry
- [benilla issue #3115] Log other units' cast starts in the combat log

## `[benilla PR #N]` (0)


The reference mover (#3087, the port of 1.12.1's own collision body) is in
upstream since 2026-12-22, landed in four stages: #3152, #3169, #3176 and #3182.

## `[benilla fix]` (4)

- [benilla fix] Lava ground glows and flows
- [benilla fix] CreateTexture and CreateFontString load the template they are given
- [benilla fix] The XML loader makes its frames itself, not through the global CreateFrame
- [benilla fix] The buyback tab's tooltip shows the sold item, not its template

## `[1.12.1 bug]` (0)


## Test and probe helpers (7)

- tests: a whole client in a unit test saves no settings to disk
- probe: WOW_HOVER_PROBE aims the unit pick too
- probe: Insert, PITCHUP's default, for the swim probes
- probe: retry auto-picked character entry once after a server refusal
- probe: the taxi probe flies any route: WOW_PROBE_TAXI_ROUTE
- tests: the fork's stages are built on GitHub after a push
- tests: three expectations for a stock install follow this fork's client

## `classicapi:` (3) and `nampower:` (1)

One commit each, and the steps after them: the layer was written in some 310 commits and is
squashed, so that a rebase onto upstream resolves a conflict once and not once per commit that
touched the file. The commits, each with its own account of what was checked, are kept at two
tags: up to 2026-12-23 at `archive/tortoise-20261223`, the review round of 2026-12-24 at
`archive/tortoise-20261224-round3`. New layer work is appended as small `classicapi:` or
`nampower:` commits after the two and folded into them at a later sync.

What the layer covers is recorded in the tree:

- `crates/benilla-pfui/SURFACE.tsv`: every ClassicAPI and Nampower name with its state (built,
  out on purpose, open).
- `crates/benilla-pfui/COMPATIBILITY.md`: every place where the layer knowingly differs from the
  ClassicAPI DLL, with the reason.

The layer follows ClassicAPI v1.27.0 and Nampower v4.6.1. The mods' own source is GPL and is not
copied into this repository.

## Credits

Commits picked from other forks keep their authors. The terrain cull (#3195) is ported from
tripleslash/benilla-bourbon. The `[benilla issue #3104]` to `#3115` commits and the two
world-map overlay commits come from Alexandr Dubinin's KeldurnPlus. The auction sell-slot,
arrival-seat and character-entry retry commits are kalistoking's (Thorsten42/benilla#1 to #3).
