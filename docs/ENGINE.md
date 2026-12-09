# NetStorm engine: technical reference

The project overview is in the [README](../README.md). This document
covers everything in depth: the interface screen by screen, how each rule
was matched to the original, testing, networking, modding and the known
gaps.

A new engine that plays **NetStorm: Islands at War** (Titanic Entertainment,
1997) from the original CD data on modern systems. It reads the shipped files
directly: `netstorm.tarc`, `d/_shapes.shp`, the `.type` unit definitions,
the mission scripts, the GIF artwork and the WAV sounds. There is no
conversion step and nothing from the CD is redistributed.

A reconstruction of the original game's C++ (a separate project, not in
this repository) was the reference for the file formats and the rules. It is not linked into this engine: every format and
mechanic was reimplemented in safe Rust, and each one cites the original
function it came from.

## Layout

| crate | role |
|-------|------|
| `ns_formats` | Original file formats: TAFF archives (`.tarc`, XOR `mydoghasfleas`), the `.type` language, `_shapes.shp` sprite banks, palettes and GIFs, mission scripts, mission maps (`.fort`), and a virtual file system that overlays mods on the CD. No game logic. |
| `ns_sim` | Deterministic simulation: integer maths, a fixed 20 Hz tick, a seeded RNG and ordered maps. It covers rules compiled from the `.type` data, islands, territory, Tetris-style bridge pieces, construction, energy, weapons, projectiles, income, victory and the computer opponents. It has no rendering dependencies and runs headless. |
| `ns_net` | Lockstep multiplayer, peer to peer: one player's game hosts the battle, paces the turns and relays inputs; peers exchange world checksums every 100 ticks to detect desyncs. Battles travel over WebRTC data channels (matchbox) or, for `--host`/`--join`, TCP. The Serenisphere's server (default port 6800) runs the lobby and introduces a battle's players; no battle traffic goes through it. |
| `ns_game` | The Bevy client: the original start screen and dialogs, the lobby, rendering (island autotiles, fringes, bridges, units, shadows, projectiles, effects), sound, the original in-game gumps, and input. |
| `ns_tools` | `nstool`, a CLI for inspecting and extracting the data. |

The layers depend in one direction only: `ns_game → ns_net → ns_sim → ns_formats`.
Anything outside `ns_game` builds and tests without a GPU.

## Building

Rust 1.85 or newer. On Windows the project builds with the GNU toolchain
(`x86_64-pc-windows-gnu`) and MinGW-w64 (WinLibs); `env.sh` puts both on
`PATH` for Git Bash. MSVC also works if Visual Studio is installed.

```sh
. ./env.sh            # Windows/Git Bash only
cargo build --release -p ns_game
```

## Running

The engine looks for the original data in `NETSTORM_DIR`, then in a `game/`
folder in any parent directory. You can also pass `--game DIR`, pointing at
the CD or an install directory (it must contain `netstorm.tarc` or `d/`).

```sh
cargo run --release -p ns_game                      # start screen
cargo run --release -p ns_game -- --skirmish --ai 3 # you against three computer lords
cargo run --release -p ns_game -- --mission surrounded
cargo run --release -p ns_game -- --server 192.168.1.5 --name Ann  # Multiplayer goes to this server first
cargo run --release -p ns_game -- --host            # a network battle without the Serenisphere (port 6800)
cargo run --release -p ns_game -- --join 192.168.1.5 --name Ann
```

Multiplayer battles are normally started from the Serenisphere (see The
interface). `--skirmish`, `--host` and `--join` skip it; the original has no
such games, and the smoke test uses them.

Other options: `--seed N`, `--speed X`, `--mute`, `--mod DIR` (repeatable),
`--autopilot` (the computer plays your seat and sends real inputs),
`--pieces I,...` and `--stock TYPE,...` (start with these bridge pieces and
finished units; see The interface), `--tabs`
(shows the bottom tab panel seen in May 1997 pre-release screenshots,
which no released build shows; see below) and
`--sound-probe` (plays test tones from fixed screen positions; see Testing).

## The interface

The UI is a port of the original's. It is laid out on the original's
640x480 screen and drawn at that size into a canvas 480 rows tall, which is
then pixel-doubled onto the window. Strokes, bevels and glyphs therefore
grow in whole pixels, as they did when the 1997 game ran full screen at
640x480 (`canvas.rs`). The canvas holds premultiplied colour, and a small
shader converts it back before it is blended over the battle, so
translucent fills keep their colour. It uses the original gump art from `fortGump` and
the original fonts (Arial; Liberation Sans elsewhere).

- **Startup.** Every start shows the publishers' logos first, as the
  original's `S_GAME_STARTUP` does (`Splash.cpp`):
  `title0.gif` ("Activision Presents") in the palette `title00.col`, then
  `title6.gif` (Titanic Entertainment) in `title06.col`. Each fills the
  640x480 screen for three seconds, and a key or a click skips both. No
  music plays under them. On the first start the intro movie follows
  (below). The start screen then opens `[Welcome]` until its second page
  has set `welcomeGiven`; after that, on the first visit of each run and
  with Tell Tips at Startup on, it opens the tip page. `--mission`, `--skirmish`, `--host`, `--join` and the test
  modes skip all of this.
- **Start screen.** `titleMenu.gif` with the original `TitleMenuGump`
  buttons: Campaign, Multiplayer,
  Demo and Help, then Intro, Credits, Options and Quit. The original also
  has an Edit button, shown only with `mayEditMissions`, which no release
  sets. Intro is shown only when the movie is on the disc. Every button is
  as wide as the widest (75 by 19 pixels), and each row is centred with 4
  pixels between buttons, the first at y = 190 and the second at y = 213.
  Each button is a `TextButtonGump`:
  - a one-pixel outline in palette entry 15 (54,51,53), corners left out;
  - a bevelled marble face in fortGump `A01`;
  - the label in font slot 0 (bold Arial, 14-pixel cell), white with a
    black shadow one pixel down and right, placed at
    x = trunc((w - 2 - text width) / 2) + 2 and
    y = trunc((h - 3 - text height) / 2) + 1.

  The start-screen marble `K00` was dithered for a palette that is not on
  the disc; with every palette that is, it comes out as coloured noise
  (`nstool palette-fit fortGump 61`). Against the 1997 retail capture all
  eight labels are pixel-identical and so is the outline. That capture shows
  both rows 25 pixels lower than the code puts them. The executable on this
  disc and the 1.0 screenshot both have 190 and 213, so the port follows
  them.

  The buttons do what the original's commands do (`front.rs`):
  - **Campaign** opens the `[Campaign]` page of `d/tell.english` in the
    Tell viewer. Its `$Menu=@{guideSpec}` becomes one entry per campaign
    guide (`d/guide*.english`, as `setup.cfg`'s `guideSpec` names them),
    and each guide's `[Overview]` lists its missions. A mission's
    `$Checked=` line enables it once the one before it is won and ticks it
    once it is won itself. Wins are kept as the original's `Done<Mission>`
    settings (`done=` in the options file). A mission script's
    `<$Config,Done…=1>` sets one, and so does any won mission (the
    tutorials' scripts mark theirs too). After a mission ends,
    its `[Succeeded]` or `[Failed]` page opens when it has one.
  - **Demo** opens `[DEMOVILLE]`, whose three entries start the demo
    battles. Each runs its mission with the computer in every seat and
    opens the mission's `[Demo]` page first.
  - **Credits** opens `[Credits]`, which leads through `[Credits6]` with
    the pages' own More, Back and Cancel buttons and their `$Timeout`s.
  - **Help** and **Options** open pop-up menus at the button. Help has General Help (F1), Technical Help and
    Version. Options has the same rows as the in-game Options menu, with
    the same check marks.
  - **Technical Help** (on both Help menus). The original ran
    `techHelpExe` on `techHelpFile` (`setup.cfg`: `\help\help.exe` and
    `\help\readme.hlp`): the Windows 95 help viewer
    on `README.HLP`, opening on the Contents of `README.CNT`. Its topics
    jump into `HELP.HLP`, `VENDOR.HLP` and `VOCAB.HLP`. Windows no longer
    has that viewer, so the port reads the four files itself
    (`ns_formats::winhelp`): the internal file system and its B-trees,
    the LZ77-compressed topic blocks, the phrase table, the fonts, the
    context hashes and titles, and the SHG pictures (run lengths and
    LZ77). It shows them in the page window: "Help Topics: NetStorm"
    with the Contents, then one topic per page. Jumps are links, Back
    returns, and the pictures (the Display Properties screenshot, the
    Activision support team) are drawn in the text. All 140 topics
    decode. 262 of the 266 jumps reach a topic; the other four go into
    Windows' own `windows.hlp`, and their macros (opening Display
    Properties) are not run.
  - **Multiplayer** (`GoMultiplayer`) enters the Serenisphere (below).

  A page's `$Timeout=` presses its button when the time runs out, as in
  the original. With Auto-Demo on, a minute at the bare start screen starts
  `DemoStormRages`, as `[BLANK]`'s `$Timeout=60,StartDemo,DemoStormRages`
  does. Escape closes a page or pop-up, or quits from the bare start
  screen.
- **Serenisphere** (`sphere.rs`, `ns_net::chal`). This is the original's
  Challenge area (`metaDisplay.cpp`), on a LAN, where players meet and
  start battles. Its text comes from `d/tell.english` and `d/help.english`,
  and its art from the original types.
  - Finding a server: it searches the LAN ("Contacting Challenge Server.")
    with a UDP broadcast on port 6800 (native builds only; a browser must
    be given the server's address). When nothing answers it opens
    `[AskLaunchRootServer]`: Become Server (also after its 10-second
    `$Timeout`), Keep Searching, or Cancel. The server shows as "LAN
    Server". `--server HOST` is contacted first, as the original's
    `rootservers.dat` named Activision's servers.
  - The sky: the battle sky. In it lie the zone's six Challenge Rings
    (`battleIsland`, 8 slots each, at the ring sprite's sockets) and the
    four Zones (`challengeIsland`), each labelled "Players:%d  Avg
    Level:%d" or "Empty".
  - Islands: every player has one. A left click sails it. A click on a
    ring joins the battle at the nearest free slot, and that slot's
    direction is where the player's home lies in the battle. Leaving a
    ring asks first (`[QueryLeaveChalBattle]`, `[QueryLeaveJoinChalBattle]`).
    A left click on a Zone travels there; a right click asks first
    (`[QueryDecendToChalLevel]`).
  - The left window: the server's name, then "Players in Zone %d"
    (click a name to look at that island), or on a ring "Players in
    Battle (Zone %d)". Each battle player has their colour box, checked
    when ready, and a light (fortGump `L06`, lit `L07`) that comes on once
    their game is connected to the BattleMaster's.
  - The BattleMaster: the first player on a ring. Their game hosts the
    battle (see Network below). They change the battle options with a click; any change
    unchecks everyone. They kick a player off with a right click
    (`Kickoff "%s"?`; `chalKickedoff.wav` plays for that player, who
    cannot rejoin until the BattleMaster leaves). They press Start Battle
    once at least two players are checked and connected.
  - The battle options: the retail game's table, with its values
    and defaults:
    - Bridge Slots 2/4/6, default 4 (the bar holds that many pieces);
    - Unit Rate Slow/Medium/Fast, default Fast. A unit laid down stays
      dimmed for 30, 15 or 8 seconds before another can be laid (15
      where no option is set);
    - Knowledge Individual/Shared;
    - Generator Range Short/Normal/Long, default Normal: the Energy of a
      Temple or Generator reaches 14, 22 or 30 cells (22 where no option is set);
    - Kill Reward 0/25/50/100%, default 25% (destroying an enemy unit
      pays that share of its cost);
    - Breakable Alliances No/Yes, default No (a complete alliance holds);
    - Storm Power per Geyser 1000/2000/3000, default 2000: what each
      geyser gives before it runs dry.
  - Excluded Units: "Excluded Units:", then the excluded units numbered
    (`~y~E%d) ~N~w%s`) or "None". The BattleMaster clicks the heading to
    pick a unit from the types a battle can build, and clicks an excluded
    unit to lift its exclusion ("Remove exclusion of %s?", Yes / No). No
    one can make or lay down an excluded unit in the battle. How the
    original added an exclusion is not recovered; the list to pick from is
    the port's.
  - `[ChalIntro]` greets the player on arrival, with its "Don't Show This
    Again" (`noShowChalIntro` in the options file); F8 shows it again.
  - After the battle, leaving it returns to the same server.

  The window is 240 pixels wide, as in the later 1024x768 capture `ns_11`,
  which draws the original's fonts and art at their own size. No capture
  of the 1997 Serenisphere at 640x480 survives.
- **Intro movie.** The CD's `movie/englishintro2x.smk` is a Smacker file:
  640x320 at 15 frames a second, 1890 frames with 22 kHz 16-bit stereo
  sound. The original plays it through RAD's `SMACKW32.DLL`. The port has
  its own decoder (`ns_formats::smacker`): the Huffman-coded 4x4 blocks
  (mono, full, skip and fill), the palette chunks, and the DPCM sound. As
  in the original, the movie plays once on the first
  start, after the logos (the `intro` option is then set), and afterwards
  from the Intro button. Setting `intro=0` in the options file plays it
  at the next start again. It is centred on the screen with black bars above and below, and
  a click or a key ends it. The two 1997 captures of the movie are frames
  543 and 1062. After the decoded frames are reduced to each capture's own
  smaller palette, 99.67% and 99.93% of their pixels are identical. The
  port's whole intro screen at frame 543 matches its capture at 99.78%.
- **Combat gump** (the 80-pixel bar on the left). From top to bottom: the
  Storm Power box, the bridge pieces, the units (finished, then in
  production), and the Sky Overview minimap. Two 5-pixel
  horizontal whammy bars divide it, as in the UberGump and ProductionGump
  constructors:
  - one in marble A00 at y = 21, drawn over the box's last two rows;
  - one in marble A01 at y = 400, above the minimap (rows 405 to 479).

  The marble textures tile from the screen origin, not from each bar's
  corner, as in the original's three bars.
- **Storm Power box.** It follows `ProductionGump::idle`:
  - the text is `~3~E~%c%d~[I%d.3]`: font slot 3 (20-pixel bold Arial)
    with a black drop shadow (`~E`), then the crystal;
  - red at 1000 or less, yellow at 2000 or less, white above;
  - it is centred horizontally (align flag 4);
  - the amount shown counts towards the real one: by 100 while more than
    300 away, by 10 while more than 30 away, otherwise by 1;
  - clicking an item you cannot afford flashes it (`flashMoney`): five blinks, 0.15 seconds per phase;
  - the label's top is 2 pixels down (`attach(0, 2.0, 2)`), and the crystal
    stands on the baseline: its hotspot is its bottom-right pixel (bounds
    -10,-13 to 0,0) and `GraphicMarkup::draw` draws it
    at the baseline, so its bottom row is row 17 (label top 2 + GDI
    ascent 15);
  - in Fort edit mode (`inEditMode`) the text is empty.

  The 1.05 demo screenshot shows the crystal alone, with no digits. In the
  port the crystal's rows (4 to 17) match the shot pixel for pixel, and
  centring a two-digit amount puts it at x 46 to 56, the shot's columns
  give or take one. So the shot's label most likely held a two-digit
  amount whose digits did not reach the screen. No code path explains that:
  - both retail `ProductionGump::idle` and the demo's `MoneyGump::idle` clear the label and print `""` in edit mode;
  - red is entry 254, (255,0,0), in every palette on the disc, and would
    still be visible if the colours were resolved under the Windows system
    palette;
  - no palette change in either build is known to hide entry 254.

  The port has no Fort edit mode, so it always draws the amount.
- **Bridge pieces and units.** The six piece slots (two columns of 40 by
  36 pixels from y = 26) and the units column below them (y = 134 to 400)
  are `CanonGump`s, drawn as in `CanonGump::pop` and `getCanonDim`:
  - each tile's box runs from its hotspot back by the shape header's
    canvas size plus 2 (`_shapes.shp` keeps `dx`, `dy`, `hot_x`, `hot_y`
    per frame, now read by `ns_formats`);
  - pieces use a fixed scale of 0.63; a unit is shrunk to fit its cell with
    two pixels to spare, never enlarged;
  - the box is centred 2 pixels right of and below the cell's middle, with
    tiles 16 by 11 pixels times the scale, rounded down to whole pixels;
  - VFX scales the bitmap by stepping through the source in 16.16 fixed
    point with a truncated step, which is not plain rounding (a 52-row
    frame shrunk to 43 rows takes a different source row at rows 7, 21 and
    35; `sprites::vfx_source`).

  The units column is a `ContentsViewGump` with the
  automatic grid of `ContentsViewGump::pop`:
  ceil(sqrt(n) x width / height) columns, and at least six rows while there
  is one. Units refreshing after one was laid down are drawn through
  `darkLookaside`, and those costing more Storm Power than there is are
  tinted red. A
  unit is drawn with its `gumpframe` line, except the four-way shooters
  (thunder and rain cannons, wind archers and blockers), which use `L00`.
  Units and pieces take the player's colours through `typeColorTable`
  (`initTypeColorTables`), on the board as in the bar:
  - bridges, altars, the bulf, walkers, flyers, the rain balloon and
    outposts swap the reserved shades directly;
  - the sun and wind balloons, the priest and the wind walker take, for
    each listed entry, the player shade nearest in HLS lightness, plus an
    offset;
  - every other type keeps its own colours.

  The bar uses the table's block for `myPlayerId` (`ArtGump::draw`); the
  board uses the owner's colour (`colorRemap[owner]`),
  which is the player's number unless a mission script names a colour
  (`aiNColor`, through `makeBrain` and `setColorRemap`). Colours are
  numbered by the original's list, `/none/blue/red/white/green/purple/
  yellow/lightblue/orange/`, whose order matches the rows of
  `playerColorTable`, so a skirmish's players are blue, red, white, green,
  purple, yellow, light blue and orange.

  `--pieces 7,4,0,21,2,3` and `--stock sunWalker,bulf,...` fill the bar for
  testing. Compared with four retail captures (six pieces, and three units
  columns of five units each), every pixel matches by palette index. The
  captures' palettes differ from `gifcloud.col` at one to seven entries
  each, a different set in each capture: such an entry never shows its
  file colour anywhere in that capture, and no port colour maps to two
  colours in a capture. The captures disagree with each other: at the 77
  background pixels where ns_5 shows (99,90,107), ns_4 and ns_6 show
  (96,94,106), entry 149's file colour, as the port does, and ns_7, ns_8
  and ns_9 show (99,90,107) or (98,91,107). The game does not explain the
  swaps:
  - in a battle, only the thunder flash changes a few palette entries,
    and those are the cloud entries 228 to 245 (see Ambient sounds below);
  - the palette's other writers (`paletteLoad` and `palleteStepFade`) set
    or scale every entry.

  So the swaps come from how the captures were made.
- **Sky Overview** (`MinimapGump`, `M`). It works as in the original
  (`updateMinimapHash` and `MinimapGump::draw`):
  - one pixel per 2x2 board cells;
  - island ground in colorGreen, bridge pieces in colorYellow, sky in
    black. These are `findColor` (nearest palette entry by squared
    distance) of (22,255,22), (255,255,22) and black, which comes to
    entries 134 (91,129,50) and 218 (239,188,45) of `gifcloud.col`;
  - no units or buildings;
  - the view as a 1-pixel white box. The overview re-centres on it whenever
    the view moves (`MinimapGump::center`);
  - "s" (the machine running the battle) or "c" (a client) in the
    bottom-left corner, in font slot 0.

  Clicking or dragging on the overview centres the view there. The
  original's boards are 256 cells (a 128-pixel overview), larger than the
  gump, so it scrolls; battles are generated on the same world. Checked against the 1.05 demo screenshot, whose
  bridges show (238,190,71) through JPEG chroma blur.
- **Game palette.** `d/setup.cfg` (XOR `mydoghasfleas`, like the archive)
  sets `fortPal`, `battlePal` and `chalPal` to `"gifcloud"`, and
  `GamePalSpec` to `{DataDir}\{local.1}.COL`. `makePal` loads that file, so every mode draws with `d/gifcloud.col`.
  The lines above them, commented out, still read `"sunny"` and
  `"cloudy"`. The same frame of the port compared with the 1.05 shot
  (mean absolute difference per region, sunny then gifcloud):
  - Storm Power box frame 7.73 then 6.94;
  - protractor 4.53 then 4.29;
  - fortGump A02 4.91 then 4.26;
  - whammy bar 6.93 then 6.02;
  - minimap frame 6.17 then 4.65.

  What remains is noise in the shot, not a difference in the port:
  - the best alignment in every region is (0,0);
  - colour (Cb, Cr) differs by only 0.2 to 1.3, and the rest is in luma;
  - the difference image is flat grain with no edges or glyphs;
  - an extra JPEG pass at quality 70 before the shot's own tables lowers
    the luma difference in four of the five regions (protractor 4.24 to
    2.96, whammy bar 5.88 to 3.74), so the shot was compressed more than
    once.

  The demo's `_shapes.shp` (an older build) has the same fortGump frames
  as the CD's, and its `GIFCLOUD.COL` is byte-identical.
- **Ambient sounds and the thunder flash** (`ambient.rs`). Every 120
  seconds of real time, from the start, `runAmbientSound` picks one of three sounds:
  - `thunderQuietDistant.wav`, centred, with a lightning flash;
  - `eagleScream.wav` at a random pan;
  - `whale.wav` at a random pan.

  A pan p of -10000 to 10000 is played from the board point half a screen
  width times sqrt(|p| / 10000) to that side, the inverse of `getXPan`. The flash (`flashPalette` and `PaletteFlasherProcess`, from `kenCloud.cpp`) adds 64 to each channel of the cloud
  entries 228 to 245, capped at 255. Those are exactly the entries
  `Gifcloud.gif` uses, so the whole sky lights up. It then moves each
  channel one step back every 1/128 second, 64 steps, and restores the
  palette. The original writes the palette only in full screen, so a
  windowed game shows no flash, and the port does the same. The original
  also flashes on one kind of ascendancy change, which the port does not
  have.
- **Knowledge window** (`F6`, View > "View Knowledge"). The SUN/WIND/RAIN/
  THUN. rows with the original marble cells. Units you cannot afford show
  red. Clicking an item opens its cost menu ("Cost: N", "Not enough Storm
  Power", Build); right-clicking it opens its help page.
- **Menu bar** (`Esc`, or move the mouse to the top edge). The original
  menus and their hot keys:
  - Game: Review Mission Objectives, Restart Mission, Leave Mission (or
    Declare a Draw, Leave Battle In Shame / Honorably), Main Menu and Quit
    Game. Leaving goes through the original confirmation pages from
    `d/tell.english`. A draw offer shows "NAME wishes to declare a Draw" to
    the others. When every surviving player has offered one, the battle ends
    with the "Draw" page. An offer nobody matches is withdrawn after 30
    seconds with "Draw Rejected". Only a player's Game menu declares one
    (`declareDraw`, is called only from `handleEvents`),
    and `drawDeclared` wants every seat with a living Priest
    to have declared, so computer players never take part and an offer
    against them always fails.
  - View: Hide buildings, Hide/Show chat, View Home Temple, View Your Priest,
    View Knowledge, Hide Island Ownership, Review Mission Objectives and View
    Player List.
  - Options, in the original's order: Full Screen / Window Mode, Sound On,
    Play Music, Wind Noise, Speaker Swap L/R, Sound Effect Volume (1–5),
    Music Volume (1–5), Edge Scroll in Fullscreen, Cursor Snap To Grid (with
    it off, the placement outline glides with the mouse), Auto-Demo and Tell
    Tips at Startup, then Pause and speed in local games. The options are
    saved to `%APPDATA%/NetStorm Engine/options.ini` (`~/.config/...`
    elsewhere).
  - Players: one entry per player, opening that player's menu.
  - About: General Help and Version.
- **Info gumps.** Right-clicking a structure shows its name, owner, alignment,
  class and health, with View Learned Knowledge, "Salvage gains N", About and
  Player >. A player's menu shows their priest and alliances, with View
  Player Info, Ignore chat, Find Priest!, Send 1000 and Request/Break
  Alliance.
- **Tell viewer.** This shows the help file (`F1`; unit pages show the
  encyclopedia picture and statistics), mission briefings (shown at the start
  and with `F8`), the player list (`F9`) and the original dialogs from
  `d/tell.english` (for example, "Alliance Requested" with Yes/No). It
  supports links, Back, the `$Button` commands and wheel scrolling.
- **Chat Window.** As in the retail `UberGump` layout, the
  board is framed by marble bars. A 5-pixel bar runs down beside the left
  column at x = 80. The chat strip fills the bottom of the screen from x = 85
  to the right edge, 91 pixels tall, under another 5-pixel bar. Drag that bar
  to resize the strip; it stays 25 pixels from the top and bottom of the
  screen. The strip starts hidden. Enter (start typing) and every incoming
  line bring it up, and `F3` or View > Hide/Show chat hides or shows it.
  Inside, the scroll-back uses the original colours: cream text
  (206,193,178) on dark grey (84,80,81). The 9-pixel scroll bar has a tan
  track (181,140,111), arrow buttons and a marble thumb, and the wheel also
  scrolls it. The input line (114,106,103) appears at the bottom while you
  type. Lines show the sender's name in their colour, and private messages
  show `<<name>>`. Enter sends to everybody; Esc stops typing. Start a
  message with `name:` to send it to one player, `allies:` for your allies or
  `battle:` for everyone. Tab completes a player's name. The chat uses font
  slot 5, Arial with a 14-pixel cell, without the drop shadow other gumps
  draw (its text context leaves flag 2 clear). The marble bars' bevels use
  the game's own lookaside tables (`createLookasides`):
  each palette colour is mapped to the nearest one at 1.5 times its value
  (light) or 0.6 times (dark).
- **Text.** The original draws all text with GDI. It creates its fonts with
  `CreateFontA`: the height is the cell, and the quality is default, which
  was not antialiased in 1997. It then caches each glyph as a one-colour
  bitmap (`makeWindowsFontData`). Each glyph is drawn at
  x = -A into a cell B + 1 pixels wide, and its width becomes B + C.
  Strings are drawn glyph by glyph (`drawCachedFontString`): each
  cell goes at the pen, which then moves on by B + C. So the glyph's A
  spacing is dropped. A bold `t` or `y` (A = -1) sits a pixel to the right
  of where GDI itself puts it, and a bold 20-pixel `1` (A = 1) a pixel to
  the left. On Windows the port does the same through GDI (`gdifont.rs`):
  Arial, Times New Roman or Courier New, cell height from the font slot,
  weight 400 or 700, non-antialiased, each glyph placed by its ABC widths.
  "11500" in the Storm Power box (the ones 8 pixels apart, not GDI's 9) and
  "Multiplayer" on the title button are pixel-identical to the 1997
  captures. Elsewhere the port falls back to Bevy's text with smoothing
  off. GDI hints glyphs to whole pixels, so an unhinted rasteriser draws
  "Host greets the battle" at 117 pixels instead of 107. Text is drawn at
  its 640x480 size on the canvas, so a one-pixel stroke becomes a 2x2 block
  at 1280x960, as in the original.
- **Tips.** With Tell Tips at Startup on, the start screen opens the
  original "Did You Know?" page once per run, with its Prior Tip, Next Tip,
  No More Tips and OK buttons (`TellTip`: Prior goes
  back a tip, Next and OK forward one). The tips come from `[TipList]` in
  `d/tell.english`, and the next tip is remembered (`nextTip`). The
  original shows no tip when a battle starts, and neither does the port.
- **Music and sound.** The CD's `music/*.mus` files are plain RIFF WAVE.
  The tracks are the ones `NetStorm.exe` names: `fanfare.mus` at the title
  and on victory, `ser22.mus` in the network lobby, a storm per element in
  battle (`sun22`, `wind22`, `rain22`, `thu22`, following the element you
  build most), `sacrifice.mus` when an enemy High Priest falls, and
  `defeat.mus`. Board sounds (explosions, gunfire, finished buildings,
  falling bridges) are in stereo and placed where they happen, with the
  two ears a screen apart. A unit test runs these positions through rodio's
  `Spatial` source, the one Bevy plays them with. A sound at the screen
  centre comes out at 0.75 in both channels. At the right edge it is 0.25
  left and 0.5 right, and two screens away about 0.05. Speaker Swap L/R
  exchanges the channels. `--sound-probe` checks the same thing on the
  real sound output: in a paused battle, it plays a 440 Hz tone from the
  right edge, the left edge and the centre, then from the right edge with
  Speaker Swap on, and prints the time of each. A loopback recording of the
  default output device measured 0.065/0.129 (left/right), 0.129/0.065,
  0.194/0.194 and 0.129/0.065.
- **Alliances and gifts.** These are simulated deterministically, so they
  work in multiplayer: an alliance is one-way until the other player agrees.
  Allies do not target each other, and a battle in which all survivors are
  allied ends in victory for all of them. Send 1000 transfers Storm Power to
  an ally.

- **Tabs** (only with `--tabs`): the bottom tab panel, `BottomTabGump`.
  No released build shows it, but thirteen pre-release screenshots dated
  7 May 1997 show it working. They are on the June 1997 Czech cover disc
  *Score* 42 ([archive.org](https://archive.org/details/score42cd),
  `CD/JP/NETSTO00-12.PCX`), at 640x480, the UI's own units. The port draws
  the panel to their measurements:
  - **Placement**: a 7-pixel bevelled marble bar runs down beside the
    combat gump. The panel runs along the bottom of the board from there to
    the right edge, under a 7-pixel bevelled marble strip (2 light rows,
    3 plain, 2 dark).
  - **Folded** (17 pixels): the first tab and the chat prompt.
  - **Open** (78 pixels): six text tabs at the left, in the shots' order:
    Friends, Players, Allies, List 1, List 2, List 3. They are 75x15
    bevelled grey buttons, 15 pixels apart. The selected one is drawn down,
    and the last runs off the bottom of the screen, as in the shots. The
    labels are a bold serif, cream with a dark brown shadow.
  - **Chat**: to the right of the tabs, on dark grey. Lines read
    `Name> text` in tan Courier New, one every 13 pixels from the top, with
    a blank line between messages, and are not wrapped. The prompt for the
    selected list (`@players :`) runs along the bottom in a white serif, 16
    pixels tall. A 10-pixel tan scroll bar with arrows sits at the right
    end.
  - **Fonts**: the shots match the retail font slots (`initFonts`) with `fontFaceName` set to Times New Roman. Slot 0 is the
    face in bold (the labels), slot 5 the face in regular (the prompt) and
    slot 1 Courier New (the chat). The sizes are measured from the shots:
    "Friends" is 48 pixels wide, and the Courier advance is 6 pixels. The
    released builds default the face to Arial, and the demo's
    `registerLocalFonts` is empty, so the May 1997 face is inferred from
    the glyph shapes.

  The tabs choose who a chat line goes to:
  - Players: everybody;
  - Allies: your allies (the manual's `Allies:` prefix);
  - Friends and the Lists: the players you last named with a
    `name, name:` prefix on that tab.

  The manual's prefixes still work on every tab. The panel opens when you
  type and when a line arrives from another player (the chat gump's
  `popupChatText` sends `commandSelectMyTab`). The up arrow opens it or
  scrolls back; the down arrow scrolls on or folds it.

  The September 1997 demo `NetStorm.exe` (archive.org item
  [NS105](https://archive.org/details/NS105)) still has its symbol table.
  Its `BottomTabGump` code agrees with the shots. Retail has the same code
  unnamed.
  - The constructor keeps a 6-pixel marble panel
    (flags 0x3400000: texture, left and right bevels) and a radio group,
    and fills the column with RGB(55,51,54).
  - `addTab` takes at most six tabs, as many as the shots show.
  - `pop` sets the column to the widest tab plus 6. The tabs are
    one tab height apart, with the top at max(0, panel height − stack
    height), so six 15-pixel tabs overflow the panel.
  - `handleEvent` selects a tab on a click and on
    `commandSelectMyTab`.

  By the demo the tabs were meant to become the fortGump `H01`–`H32` image
  tabs (Construction, Teleport, Chat, Help, Badges, Friends, Spy, Stat).
  No build ever adds them to the panel and no screenshot shows them, so
  the port uses the tabs the screenshots show.

  No released build ever shows the panel. Every official build was
  checked:
  - the September 1997 demo;
  - retail v10.37: the US and the February 1998 Japanese discs
    ([archive.org](https://archive.org/details/netstorm-islands-at-war-jp-1998-win-10.37))
    carry a byte-identical `NetStorm.exe`;
  - the last official patch, v10.62 (February 1998). Its exe was rebuilt
    from `nsp37_62.zip` in archive.org's
    [patch collection](https://archive.org/details/video-game-patches_n)
    by re-implementing Titanic's `zpatch` diff format, without running the
    patcher.

  In all three, nothing calls the constructor or `addTab`. The shipped config defines none of the tab
  availability keys that `addTab` reads, and the demo's
  `make…TabAvailable` functions are empty. The shipped game has the plain
  Chat Window instead. Period sources agree:
  - the manual ([archive.org](https://archive.org/details/NetstormManual),
    p. 31) lists only the Battle and Production windows;
  - the release screenshots (the NS105 item's own and
    [Wikipedia's](https://en.wikipedia.org/wiki/File:NetStorm_Screenshot.jpg))
    have no panel.

  The battle screen therefore matches the released game, and the panel
  appears only with `--tabs`.

Production works as in the original (`help.english`, "Workshops",
"Production Window", "Energy"):
- The Priest raises Workshops (Sun 800, Wind, Rain and Thunder 1000) from
  his menu, of an alignment he has Knowledge of.
- A finished Workshop has two Production Slots, and one more for each of
  at most two Upgrades. An Upgrade costs the Workshop's own cost.
- Right-click a Workshop to fill a slot ("Produce ...") with Knowledge of
  its alignment; a slot, once filled, stays filled.
- Everything in the slots, the Golem (while there is a Temple) and the
  mission's `myProd` make up the Production Window. Items stay there
  however often they are laid down, and leave with their Workshop.
- Laying an item down pays its Storm Power then. The unit is then built
  on the spot, and the item stays dimmed for the Unit Rate.
- A unit is built only while it gets the Energy it needs (`mana`): one
  unit of Energy per letter, each from its own finished Temple or
  Generator in range. A Temple or Generator gives its theme's Energy
  (Wind, Rain or Thunder), and a Sun need takes any kind. Without that
  Energy it cannot be placed, and its construction stops while the
  Energy is lost. A finished unit needs none: weapons fire at full
  strength without Generators.
- Missing costs and Energy follow the original's type finalize:
  - cost: level x 200, or level x 400 for transports;
  - Energy: the theme's letter; at level 2, that plus a Sun; at level 3,
    the theme twice plus a Sun.

  So the Sun Disc Thrower costs 200 and needs one Sun, and the Rain Cannon
  needs Rain plus Sun. The Golem is free.
- While placing, the Energy icons beside the cursor are lit or grey
  (`mana.type`), and a weapon shows the ring of its reach. Left-click a
  building to show its range: a weapon's reach, or a Temple's or
  Generator's Energy.
- Missions' `techAllowed` limits what may be built at all.

Computer players are the original's `Brain` (see "Computer players"
below). Bridge pieces accumulate in the bar, up to four.

**Controls** (from the original help, "NetStorm User Interface"):

| Input | Action |
|-------|--------|
| Click a bridge piece or item in the bar, then click the board | Place it |
| Right-click | Rotate a held piece, or cancel |
| Right-click a structure | Open its info gump |
| `Q` `W` / `A` `S` / `Z` `X` | Grab a bridge piece from the bar |
| `B` / Space | Cycle bridge pieces |
| `R` | Rotate |
| `Delete` | Sell tool |
| `F1` | General Help |
| `F2` | Hide buildings (draw them translucent) |
| Enter | Type into the Chat Window (Enter again sends, Esc stops) |
| `F3` | Show/hide the Chat Window |
| `F4` or `H` | View your Home Temple |
| `F5` or `P` | View your Priest |
| `F6` (or `C`) | Knowledge window |
| `F7` | Hide island ownership |
| `F8` | Mission objectives |
| `F9` | Player list |
| `Shift`+`F9` or Pause | Pause (local games) |
| `Shift`+`F7` or `F12` | Screenshot |
| `Tab` | Cycle through your last five placed units |
| `N` or `Ctrl`+`F5` | Cycle through your transports |
| `U` | Jump to your most recently lost unit |
| `Shift`+digit, then the digit | Remember a screen position, then return to it |
| `Alt` or middle mouse button | Scroll towards the cursor |
| Screen edges (full screen) | Scroll |
| Arrows | Scroll |
| Wheel | Zoom, or scroll a Tell page or the Chat Window |
| `+` / `-` | Change speed (local games only) |
| `M` | Toggle the Sky Overview |
| `F11` | Debug overlay |
| Esc | Close the top gump. With nothing open, it shows or hides the menu bar. |

While you type into the Chat Window, the keyboard goes to it.

Missions: `breakingthrough demostormrages dissolvedalliance enemyterritory
finalconfrontation fragilefortune guardmyback masterofwhirligigs rainvsrain
runforit savetheisland surrounded thenoose thewarbegins thunderingpower
totherescue vicious`.

## Testing

```sh
cargo test --workspace   # formats, rules, determinism, networking
scripts/smoke.sh         # end-to-end against the CD: opens windows, plays unattended
```

The data-driven tests check the formats against the real CD (258 archive
entries, 101 sprite banks, unit stats such as the rain cannon's 600 cost and
28-cell range, and all 17 missions). They also replay every mission twice
with AIs in every seat and require bit-identical results. They skip
themselves when the CD is not present.

`scripts/smoke.sh` runs three scenarios, each with `--autotest SECONDS
--screenshot PATH`:

1. A skirmish.
2. A five-player campaign mission.
3. A two-process network game over loopback, in which the autopilot's moves
   travel as real network inputs.

Each run saves a JSON report and the screenshots listed below. The mission
run then uses Restart Mission and captures the new match (`-restart`). In
the network run, each peer greets the other in chat early on, and the
`-tell` capture shows both lines in each peer's Chat Window.

It exits non-zero if nothing happened or the peers desynced. The two network
peers must finish on the same tick with the same world checksum.

`--front-test PATH` screenshots each start-screen view to `PATH-VIEW.png`,
then exits. The views are:
- `main`: the bare start screen;
- `campaign`: the `[Campaign]` page;
- `guide`: guide 2's mission list;
- `demo`: `[DEMOVILLE]`;
- `credits`: `[Credits]`;
- `about`: Version;
- `help`, `options`: the two pop-up menus;
- `intro`: the intro movie at frame 543, the frame of the 1997 capture;
- `techhelp`: Technical Help's Contents;
- `techhelp-topic`: the "Color Settings" topic at its picture.

During `--autotest`, the in-game interface is captured next to the
screenshot:
- `-production`: the Knowledge window and cost menu.
- `-menus`: the Players menu and an info gump.
- `-tell`: the Chat Window with sent messages, plus a unit help page, or in
  a mission the briefing.
- `-game-menu`: the Game menu.
- `-options`: the Options menu with the volume sub-menu.
- `-players`: the player list.
- `-stats`: the Stat page over the folded bottom tab panel (`--tabs`).
- `-tabs-chat`: the panel opened by a chat line from another player.
- `-overview`: the whole board.
- `-tips`: the "Did You Know?" page.
- `-draw`: in a battle still undecided, every seat declares a draw and the
  "Draw" page opens.
- `-snap-on`, `-snap-off`: a held bridge piece with the cursor 85% into a
  cell, with Cursor Snap To Grid on and off.

Setting `NETSTORM_AUTO_DEMO_SECS=5` shortens the Auto-Demo wait for
testing. `NETSTORM_THUNDER_SHOT=PATH` forces one thunder flash a second
into the battle, windowed or not, and saves `PATH` at the flash and
`PATH-after` once it has faded. In the flash shot the sky is each cloud
entry's file colour plus 64 (capped), and in the other it is the file
colours.

`NS_AUTOTEST_STAGE` stages a scene in a local game and saves it next to
the screenshot: `altar` chains the enemy Priest at an Altar beside your
own (`-captive`, then `-sacrifice` once the runes start), and `fence`
lays two Barricade posts with their field and selects a Sun Cannon to
show its lanes (`-fence`). `stream` lays a Sun Cannon from a Workshop beside the Priest and shoots
the Storm Power Stream on its way (`-stream`). `dudes` destroys a Workshop
far from the Priest and sets its Nimbians alight a moment later
(`-dudes`). `altar3` starts a skirmish player (one kept
human with `--stock`) with a level 3 Altar, as a profile would.

Combining `--autotest` with `--front-test` leaves the match through Main
Menu afterwards and captures the start screens, which checks that the match
is taken down cleanly.

`--sphere-test PATH` visits the Serenisphere and exits:
1. `PATH-ask`: the "Launch Challenge Server?" page.
2. It becomes the server. `PATH-intro`: the `[ChalIntro]` page.
3. Two bots join. `PATH-zone`: the three islands in Zone 1.
4. The player joins a ring as BattleMaster; the bots take slots 3 and 6,
   connect to the player's game and check their boxes, then the player
   checks theirs. `PATH-ring`, once every island has reached its slot.
5. It opens the exclusion list (the BattleMaster excluded the first two
   units while the bots joined). `PATH-exclude`.
6. It presses Start Battle. `PATH-battle`, three seconds into the battle,
   played over the network with the bots' connections. The log lists the
   options and exclusions the battle runs with.

## Network

Battles are peer to peer. A server is only there to bring players
together; it never carries a battle.

- **The Serenisphere's server** (`ns_net::chal`, `ns_net::signal`), one
  TCP port (6800 by default), all WebSocket. The Multiplayer button tries
  the public one first, `wss://netstorm.crowdpc.net` (`--server` or the
  Options' `server=` choose another; `--server none` searches only the
  LAN), then the LAN, then offers to become one:
  - `/chal`, the lobby: zones, rings, islands, options and checks. Each
    WebSocket message is one `ChalMsg`.
  - `/h~ROOM` and `/j~ROOM`, signaling for one battle (matchbox's
    protocol). The BattleMaster's game is the room's host and names the
    room to the lobby; each other player on the ring joins it and is
    introduced to the host alone (a star, not a mesh). A guest may come
    before the host.
  - Native builds also answer the LAN search on UDP 6800.
- **Battles** (`ns_net::Host`, `ns_net::Client`): the host paces the
  lockstep turns and relays every player's inputs. They travel over a
  reliable WebRTC data channel (`ns_net::link`, using `matchbox_socket`),
  in pieces of at most 16 KiB that every browser passes. The same code
  builds for WebAssembly, so a browser can host or join; a browser page
  served over HTTPS needs the server behind TLS (`wss://`).
- **Crossing routers**: each game asks a STUN server for its public
  address. About one pair of players in ten cannot reach each other that
  way (both behind strict routers or mobile networks); a TURN server then
  relays their battle. A server may offer both (`ChalMsg::Ice`): the
  public one offers its coturn at `turn.crowdpc.net:3478`, with
  credentials minted for each player from coturn's `static-auth-secret`
  and good for a day (coturn's `use-auth-secret`), so no password ships
  with the game. A LAN server offers none, and the game falls back to
  Google's public STUN servers. A player can set their own servers in the
  Options file (`options.ini` in the settings folder), which then win:

  ```ini
  stun=stun:stun.l.google.com:19302
  turn=turn:turn.example.org:3478
  turnUser=NAME
  turnPass=SECRET
  ```

  or for one run with `--stun URL` (repeatable; `--stun none` for LAN
  addresses only), `--turn URL`, `--turn-user`, `--turn-pass`.
- **`--host [PORT]` / `--join HOST[:PORT]`** play the same battle over a
  direct TCP connection (the host must be reachable), without the
  Serenisphere; the smoke test uses them.
- **Running a server**: `netstorm-server` (`cargo build --release -p
  ns_net --bin netstorm-server`) is the server without a game:

  ```sh
  netstorm-server --bind 127.0.0.1 --port 6800 --no-lan --name Serenisphere       --stun stun:turn.example.org:3478       --turn "turn:turn.example.org:3478?transport=udp"       --turn "turn:turn.example.org:3478?transport=tcp"       --turn-secret-file /etc/coturn/turnserver.conf
  ```

  Put it behind a TLS proxy for `wss://` (Caddy: `netstorm.example.org {
  reverse_proxy 127.0.0.1:6800 }`). `netstorm-server --check URL` tries
  a running server: login, the STUN/TURN offer, a TURN allocation with
  the offered credentials, and two peers meeting through its signaling.
  The public server runs this way as the systemd service
  `netstorm-server` (binary in `/opt/netstorm`, the TURN secret read
  from coturn's config through `LoadCredential`), behind Caddy.

## Modding

A mod is a directory laid out like the game's data (`d/…`, `sound/…`).
Files in it replace or add to the CD's files with the same path,
case-insensitively, and later `--mod` arguments win. Units are defined
by their `.type` file, so balance changes are text edits:

```sh
mkdir -p mods/cheap/d
nstool cat d/raincannon.type > mods/cheap/d/raincannon.type   # edit "cost = 600;"
nstool --mod mods/cheap types cost | grep raincannon
cargo run -p ns_game -- --mod mods/cheap --skirmish
```

`nstool` subcommands: `list`, `cat PATH`, `extract PATH OUT`, `types [KEYS…]`,
`frames TYPE` (labels, sizes and flags of each sprite line),
`sheet TYPE out.png`, `export-all DIR`, `mission NAME` and
`movie FILE DIR [FRAMES…]` (the given frames of a Smacker movie as PNG
and its sound as `sound.wav`).

All players in a network game must load the same mods. The checksum
exchange reports a mismatch as a desync.

## Status and known gaps

Working:
- Data loading and inspection.
- **Battle maps** (`ns_sim::battlemap`), as `islandbuilder.cpp` builds
  them: the 256x256-cell world, each player's
  home two by two chunks four out from the middle in the player's
  direction (`ChunkMap.cpp`: players 1 and 2 south and
  north, 3 and 4 west and east, the rest the corners, or the ring's
  slots), grown as a fort's territory grows from the seed in the
  player's profile (a computer player's is drawn); then the archipelago:
  122 seed cells on unclaimed chunks (the margin of 2 chunks,
  (2m+2)^2*85/25) drawn from the terrain generator seeded
  with the first claimed chunk's seed times 93; a ground budget of twice
  a draw between halves of 15% and 35% of the world (seed times 443); growth by 3x3 floods round random ground cells, ended
  by a thousand misses in a row, so that some skies keep
  a few islands and the rest a fifth to a quarter ground; the homes'
  chunks cleared; one filling pass and wearing away of thin ground until
  nothing changes. Homes get their edge farms. Initial geysers ("Creating initial geysers"):
  the nugget placer with `predictableGeysers` on. Three
  geysers go round each of the first three players' homes and four round
  the others', drawn from one LCG seeded 0xFED
  within four cells of the home's chunks. Then (12 - n) x n
  more go over the whole battle for n players, in two
  halves from a fresh LCG seeded 0xFED, more than twelve cells from any
  home's bounds. Each draw takes a row, then a column, as the bottom-right of a three by three patch. Round
  the homes, and in the second half, the patch must be open sky and
  becomes the geyser's islet; in the first half it must be free ground of
  the archipelago, where the geyser stands as it is (only the Auto-Demo
  puts both halves in the sky: `Guide::isDemo`, the mission's flag). A hundred misses in a row
  end a run.
- Island, fringe and bridge rendering with the original tiles.
- Directional cannon sprites, walking priests, animated geysers, shadows,
  sounds, and building placement on claimed islands.
- Bridge pieces with cooldown, and territory claiming by bridging to
  neutral islands. A bridge stands while it joins ground through bridge
  cells (anyone's); cut off, the rest weakens and falls (see Bridge
  strength). The bridges of a player who is out fall at once. A few forts
  hold bridges hanging in the open sky; the bridge scan brings those
  down too.
- Energy from Temples and Generators, needed to build and not to run.
- Workshops, Production Slots, Upgrades and the Production Window.
- Weapons that use the original range and damage figures.
- Defeat when the high priest dies (by falling, or sacrificed).
- Team victory, mission players, alliances, technology and starting money.
- **Mission maps from the `.fort` files** (`ns_formats::fort`,
  `ns_sim::fortmap`). A fort is a section catalog:
  20 territory records (a puzzle-piece shape of 16x16-cell chunks, their
  place on the 256x256-cell world, and a terrain seed), a table of type-name
  hashes, and object lists for the neutral world (`Chaff`) and each
  territory (`Terr00`-`Terr19`). All 23 forts on the disc decode
  byte for byte. Territories become islands exactly as `islandbuilder.cpp`
  grows them: a 4x4 core per chunk placed by the
  territory's seed, strips two cells wide to the sides its puzzle piece
  joins, a 10x10 block in its second chunk, growth by 3x3 floods drawn
  from the original's terrain generator (seeded per chunk),
  and two filling passes. Every saved building of every mission stands
  on that ground with nothing added. Edge farms are laid as the original
  lays them (`populateTerritory`: 20 a chunk in 3-by-3
  patches round what the fort holds, the generator seeded with the seed
  times 77); nothing is built on a farm and nobody walks over one
  (`dropBlocking walkBlocking`). Geysers stand on
  their `noIsland` islets, saved bridges are laid finished, and every
  saved building, priest and temple is placed. Every player the fort
  holds other than the local one is a computer player: its unnumbered
  `ai...` keys apply first, then its own `ai<N>...` keys. A mission with `randGeysers` gets four more geysers per
  held territory, a few bridge pieces from home. The demo
  "The Storm Rages" is fought without geysers, as in the original:
  "Creating initial geysers" runs for `randGeysers` (demo `TutorialMission::initVars`), `stormGeysers` (`NormalMission`), a server's battle outside a mission (demo `updateLoginStatus`), the `CreateInitialGeysers`
  command and an Alt debug key, and its mission (the same in the demo
  build, whose files are the retail ones XORed with `mydoghasfleas`)
  sets none of these; nor `moreGeysers`, so the storm makes none either
  (`disallowStormDistribution`). Its fort holds none.
  "Enemy Territory" is the same: its fort has no geyser and its
  mission none of the keys (its sides live on start money and
  `aiMoneyRechargeRate`).
  "Bridge the Gap" starts with none: its tutorial makes them at page C.
- Storm Crystals, as in the original (`help.english`, "Acquiring Storm
  Power"): a geyser pays nothing by itself. Left-click the Priest (or a
  Ground Transport), then left-click a geyser: he walks there over ground
  and bridges (`speed` cells a second, 1.8 for the Priest), takes a
  crystal (`nugget.type`'s `cost`, 200), carries it to the Temple
  (`vortex` types) and loops until the geyser is empty (`geyser.type`'s
  `cost`, 2000, or the `geyserYield` option); an empty geyser becomes an
  `emptyGeyser` and the walker goes on to the nearest geyser with
  crystals left. A click on open ground walks him there, a click on a
  crystal lying about fetches it home. Walkers stand on any ground and
  fall with it. Players without a Temple (the builtin test rules)
  deliver to their altar. A walker takes or hands over a crystal where
  its path ends and sets off again at once, as the original's
  `CarrierType::notifyEndOfPath` does; "Drop Storm Crystal" (right-click it) puts the crystal
  down beside it, and the crystal keeps its worth. Computer players
  send their transports to the geysers joined to their ground.
- Routes as the original's (`path.cpp`): a search four
  ways from the destination numbers the cells by distance, and the walker
  follows the numbers down, by preference diagonally (both sides of a
  diagonal step must be on the way too), then straight on, then turning
  (direction order and side rules from the original's tables). Every step must join the two surfaces
  (`buildSurfacePath`, asks `canConnect` of each):
  island ground joins island ground, a bridge tile joins only along its
  letter's open sides, and a bridge frame has no corners (its second
  letter is `P`), so nobody steps diagonally onto, off or past a bridge
  tile. Each leg takes its length over `speed` and each turn its
  angle over `turningSpeed`, as `TimedRoute::setTimes`
  times them.
- Walkers cross the outermost ring of a building's footprint, as `place` writes `footprintFlags` into the terrain
  the route reads. The inside of a Temple, Workshop, Outpost, emplacement
  (weapons, Generators, farms, fences, wells), Altar, geyser or Residence
  blocks them, except for a lane down an Altar's middle column from its
  top edge to its centre. Crystals, Obelisks and trees block nothing, and
  a `walkBlocking` piece blocks all of its cells. Among equally short
  steps the route takes the side columns of such a building (less the
  corners) last, when it stands on island ground (`ns_path_prefer_unbuilt`, always on; the route trace adds 30 to a
  step onto ground `place` marked).
- Walkers wait for each other: one finds the next cell taken, waits a
  second, then goes round; with no way round (a one-cell bridge) it
  squeezes past. They turn an eighth at a time at `turningSpeed` (the
  Bulf at 90 degrees a second). "If a Priest or a Crystal Crab is
  standing on a dangerous bridge, it will try to move automatically to a
  safer position" (`help.english`). `adjust` does this
  when a cell drops to level 5 or below, for a `priest` or `rainWalker`
  standing there. Those two keep off such
  cells. The other Ground Transports keep off cracked cells and "stop
  before falling to their deaths". The Golem (`sunWalker`) "will walk
  straight off a bridge if it is broken". Aerial Transports (`balloon` types) fly:
  they go anywhere on the board, stand in nobody's way and never fall.
- Transports (Golem, Crystal Crab, Sail Skater, Bulf, Balloon, Cloud
  Floater, Air Ship) are laid from the Production Window like units. The
  Golem is there while its owner has a finished Temple, and is free.
- Capture and Sacrifice (`help.english`, "How To Capture and
  Sacrifice"). Battle units cannot kill a Priest: at half his Hit Points
  he is immobilized, drops what he carries, and a force field
  (`forceField.type`) keeps him alive at 1 Hit Point however long the
  guns fire. He heals a sixth of his Hit Points every eight seconds
  (`PriestType::regularCall`) and gets up at half, but
  only while his side has a Temple: without one he stays down just short
  of it (`specialPriestSetHitPoints`). A transport sent onto an immobilized enemy
  Priest picks him up (a Priest cannot carry a Priest) and takes him to
  its side's Altar, where he is chained in the Sacrificial Circle.
  "Release Priest" lets him go, fully healed. Its own Priest, sent to
  the Altar (`startTheSacrifice`), raises five runes, each at its own
  place on the Altar's ring, walking round from one to the next
  (`marchPriest` and `getWalkPos`). At each he
  takes his chanting position, 1.96, 2.25, 1.88, 2.22 and 2.41 seconds
  (`chantTimes`, timed from
  `DaisType::notifyPriestArrived`), then chants while the
  rune is raised in its bowl (`buildRune`, over
  `getCountdown` seconds: 10 in a single-player battle, and
  in multiplayer 25 while the captive's player is logged in, else 7; the
  port's players stay logged in, and a skirmish counts as multiplayer).
  The rune stands where `getRunePos` puts it. The places are the
  Altar's far corner moved by the pixel offsets of the dais frame and
  the rune frame for that rune, which every `_shapes.shp` frame keeps
  at the end of its 36-byte prefix: from the top-left cell, (0, 1),
  (0, 6), (6, 6), (6, 2) and (4, 0). Each of the first four runes
  burns one of the Altar's rune bridges, eleven frames a tenth of a
  second apart (`burnBridge`), while he walks on. The fifth starts the
  Sacrifice's fire (`AltarType::startSacrifice`): the
  Altar's 74 `L` frames, 0.12 seconds each, after which the captive is
  gone and his side is out. Until then the Altar draws him struggling in
  the chains (`altar.type`'s `O` frames). The Altar itself is
  `dais.type` as `dais.cpp` draws it (a mission's `techAllowed` may
  name either `dais` or `altar`; both allow it): built on frames 0-2 of line `N`,
  `M` or `L` for level 1, 2 or 3, standing on bank frame
  3, 64 or 120 (`P03`, `P64`, `O20`) and its runes eleven
  frames apart from there. If that Priest is immobilized
  meanwhile, or the Altar is hit, the captive escapes; if his carrier is
  destroyed he is let go where it was, and falls if that was the sky.
- The Priest builds: "Build Altar" (500) or a Temple from his menu, then a
  click places it, paid at once; it grows only while he stands by it
  (an immobilized Priest builds nothing). Click the Priest, then the
  site, to send him back to an unfinished one, or to an Altar to perform
  a Sacrifice. A battle's home is grown from two by two chunks, with
  room for an Altar beside the Temple. Computer players make their `Collectors` transports on
  random spots of their home, raise an Altar once an enemy Priest lies
  captured, carry immobilized Priests off and sacrifice them.
- No fog of war, as in the original: its Sky Overview draws every ground
  cell (`spot & 2`, `updateMinimapHash`), and no visibility
  mask or reveal command was found.
- **Spells and Obelisks** (`help.english`, "Spells"). An Obelisk
  (`buried.type`) holds one Spell (`bomb` types); a fort saves it as the
  Obelisk's selection. Click a Ground Transport, then an Obelisk: it walks
  beside it and reads it (the Obelisk is used up). "Cast …" on the
  transport's menu spends the Spell's Storm Power and takes five seconds
  standing still, taking no orders (`bombCountdown`, 5.0, which
  `BombType::regularCall` waits out; `selectObject` skips a
  casting transport); the Spell centres on the caster and spares it.
  Devastation and the other explosives wreck units and unhardened bridge
  cells in reach (a Priest is only immobilized, left at his last Hit
  Point, so he stays down about fifty seconds while he regenerates); Hardener hardens bridges,
  Heal restores, Paralysis and Invisibility last 30 seconds, Treason turns
  units, platforms and bridges over. In multiplayer an idle Priest may
  "Pray" for a minute to receive Divine Intervention
  (`bombSpecialOne`): `handleRequestPray` starts a
  once-a-second process that grants it on its 60th call, and ordering
  the Priest away, or his being frozen, immobilized or carried off, ends
  the prayer. A third of the generated sky's rising islets
  are Obelisks with a random Spell, weighted by level (20/30/50/100 for
  levels 0-3, `gem.cpp`). The original's
  computer players cast no Spells; the port's autopilot fetches them
  from Obelisks beside its land and casts explosives at crowds.
- **Outposts** (multiplayer). The Priest raises one (600); a neutral
  island goes to the player with the most finished Outposts on it (a tie
  leaves it nobody's), and an Outpost takes Storm Crystals in like a
  Temple.
- **The Temple's ward.** A finished Temple wards its home island: enemy
  bridges cannot claim it.
- **Sacrifice gifts** (multiplayer). The winner of a Sacrifice gets the
  `SacrificeMenu` page. Its `*TECHLIST*` (the theme list;
  demo `menuAddSacrificeList`) has, for each theme
  in the original's order (Wind, Rain, Thunder, Sun: `themeNames`), a yellow heading (`~y%s`, not to be picked), every unit of
  exactly the level of the Altar the Sacrifice was made on ("%s (Level
  %d)": `getTechOfTheme`, asks for that one level; the Golem
  is left out), those already known greyed out (`findContainedType`),
  and a separator, also under a theme with no units. Like every Tell
  page's `$Menu` and `$Checked` entries, these make one pop-up menu
  (`menuPop`), in the right-click menus' marble and
  rows, centred 10 pixels under the text and at least 20 from the
  page's left; the page widens to the menu plus 40 and grows by its
  height plus 10, the buttons under it. Then it offers
  one of:
  - "Upgrade Altar to Level %d", only for an Altar on the home island
    (`WarnCantUpgradeAltarOffHomeIsland`);
  - "Altar at Max Level" (level 3);
  - "ADVANCE TO RANK %s!!", once every unit is known.

  Last comes "Get 5,000" and the Storm Power crystal (`~[IfortGump.3]`),
  which is also the gift when the
  page's 15 seconds run out (`RequestStormpower`). Knowledge opens
  `NewTech` and uses the Altar up ("Your Altar is consumed!"). An
  Upgrade opens `AltarUpgrade` and holds from the next battle, when the
  Upgraded Altar stands on the home island from the start, on its
  level's frames (above). A new Rank opens `NewRank`: the
  Knowledge starts over with the basics. Computer players choose for
  themselves: a Rank, else an Upgrade, else the highest unit on offer.
- **Profile** (multiplayer). What the original's servers kept, the port
  keeps in `profile.ini` beside the Options: the Knowledge, the Altar's
  level, the Rank, and games played and won. A new player knows the
  Golem, the Sun Disc Thrower, the Sun Cannon and one Generator
  (`Generator[playerId % 3]`; the port takes a hash of
  the name for the account number). It is saved whenever the Furies give
  something and when a battle ends or is left. The home island is the
  fort's: "the only island that will persist from battle to battle"
  (`help.english`). When a battle ends or is left, the buildings standing
  whole on it are saved (`fort=` in `profile.ini`: type, cell from the
  island's corner, facing, Upgrades; up to 96). The island grows from
  the same seed, so the next battle puts them back where they stood,
  finished. The Temple, the Residence and the Priest come with every
  home, and a kept Altar takes the Altar's level. A building that no
  longer fits is lost: the Temple of the new seat's alignment may stand
  in its way. Skirmish and network
  battles (LAN and Serenisphere) start each human from his profile; the
  network setup carries every player's. Computer players know
  everything. The player page shows the Rank.
- **Ranks** (`help.english`, "Rank"). For every Rank a player stands
  above another, his shots hit that player's units harder and theirs hit
  his more softly: "a difference of four Ranks means you'll be killing
  enemy units two to one; at eight Ranks, three to one". In multiplayer
  `takeDamage` scales each hit (`adjustDamageForRank`): d Ranks above deal (d + 8) / 8 of it, d Ranks below
  8 / (d + 8). Ranks run from 0 to 139 (`getMaxRank`: the
  `icon` type's 14 major ranks, its `C` frames, times its 10 minor ones,
  its `B` frames, less one; `help.english` pictures only the first
  fourteen). A Rank's picture (`getRankIcon`) is `B(r mod
  10)`, after `C(r / 10 - 1)` from Rank 10 on. It stands before each
  chat line (the sender's), each name in the Players menu and Player
  List (multiplayer), on the player page, in "ADVANCE TO RANK" and on
  `NewRank`. Markup pictures such as `<!"icon.B4">` count frames in
  their cluster from 0, as `~[Iicon.B%d]` does.
- **Aerial Attack** (`help.english`, "Aerial Attack Units"). A finished
  base (`sunAviary`, `rainAviary`, `windAviary`) makes its attacker
  (`sunFlyer` and so on, the base's name with `flyer`), and makes another
  when it is lost, on the base's own clock (its frames step every 0.2
  seconds). The Whirligig's base (`SunAviaryProcess`) sways, then raises the attacker: the first 9 seconds after
  the base stands, a new one 2.8 seconds after a loss
  (`notifyDependParentDeath`, puts it back at frame 0x0B). The
  Man o' War's base makes its first in 2.2 seconds; after a
  loss it waits 10 to 14 whole seconds (`fastRandomInt(10000, 15000) /
  1000`) and 2.2 more. The Devil Maker (`WindAviaryProcess`) waits a second, spins up for six and lets its Dust Devil go;
  when the devil is gone it spins on the same clock, so the next comes at
  once, or six seconds after the last left if that is later. A Dust
  Devil lasts twenty seconds: the code calls it every 0.25 seconds and
  ends it on the 80th call (`WindFlyerType::regularCall`),
  where the help says "lasts for ten seconds, and regenerates ... every
  twenty seconds". The attacker flies
  straight from target to target within its 30-cell range of the base
  (`BaseFlyerProcess::process`: its place, kept in
  fractions of a cell, moves each tick by the speed's share of the way
  to the target, all of it when nearer; the port keeps it to 1/256 of a
  position unit), hovers near home with nothing to strike, and flies all
  the way in when it goes home to refuel, bombs at the base's strength, never goes after a transport or a
  Priest, and no more than three attackers share one target. The Dust
  Devil drops no bombs (`WindFlyerProcess::attack` is empty):
  every 0.25 seconds it harms up to ten things on the cell under it by
  its `hpPerSec` times 0.25, friend or foe, all but its own side's Devil
  Makers, and cracks the bridge there (`regularCall`, `takeDamage` has
  no ally test). The
  Whirligig's fuel lasts a minute from when it first finds a target, or
  from when it leaves its base refuelled (`getReturnTime`, 60, set in
  `searchForTarget` and on leaving; only the
  Sun flyer ever reads it, so the Wind flyer's 25 is unused); it then
  flies home, where the base catches it with the sway it launches with
  (state 9: 31 steps of 0.2 seconds, `SunAviaryProcess`) and
  lets it go 6.2 seconds later; it falls when its base is gone. The Dust Devil lasts its
  twenty seconds and the Man o' War its minute. It costs nothing and is
  worth nothing. Ground weapons shoot the Whirligig and the Man o' War;
  the Dust Devil gives no `maxHitPoints` ("they're invulnerable!"), and
  what has none has no hit points (`hasHitPoints`: typeflag
  0x10, set as the key is read), so no gun picks it
  (`isGoodTarget`) and nothing harms it. The same holds for the
  Growing Ice Tower, the Temple and the Altar.
- **Where units go.** Units go on islands, platforms or off the end of a
  bridge, not along its side ("Units go on an island or off the end of a
  bridge, not its side"). Generators go into any Workshop; other
  Knowledge needs a Workshop of its theme.
- **Energy rays and the Storm Power stream.** When a unit is laid, every
  letter of its `mana` takes the nearest source with that Energy
  (`mana_pick`), which sends it one manabolt
  (`manabolt.type`, 18 cells a second, in the source's Energy colour). A bolt flies straight: its route is built
  with no rise. A new build site gets the
  Storm Power Stream from the Workshop (or Temple) that makes it: an
  unseen `teleportEffect` flies straight there at its
  `speed`, 12 cells a second, trailing a fiery tail (`Streak`, `FieryTail.cpp`): ten particles round the head as it
  starts, then two a frame, each within 3 pixels of where the head was.
  Each is drawn as a line from where it was left to where the head is
  now, for 2 seconds, starting grey, whitening in its first half second
  and turning blue as it dies (`getStreakColorList`: eight
  palette entries from blue to white, then three from white to grey,
  picked by the life left; the entries are fitted to each line as
  `ColorLine` does: the `n x 2.4` palette entries nearest
  the line, and of those the one nearest each of `n` even points along
  it, the last made the far end's own). The tail goes with the head when
  it arrives.
- **No Sun Generator.** `sunbattery.type` is not offered, as in the
  original: it has no sprite bank and no name, the help never mentions
  it, and a new player's Generator is the Wind, Rain or Thunder one.
- **Lines of fire** (`GunProcess`). Cannons (`group cannon`)
  look down four lanes, one cell wide and `range` long, from the muzzle
  (`find_nearest`), and shoot the nearest unit or bridge cell in one. The
  Rain and Thunder cannons fire only down the lane they were laid facing;
  the Sun Cannon turns to any of the four. Archers search a circle
  (`choose_best`), except the Crossbow (`windArcher`), which sees only
  30 degrees either side of its facing. The Lightning
  Tower (`thunderArcher`) shoots only aerial units. An archer takes the
  nearest target in reach by its weighted distance: the squared distance
  in cells to the target's nearest point, plus 1000 for anything but an
  Aerial Attacker (`typeflags flyer`; `archerSearchForTarget`, `archerGetWeightedSqrDist`), so an attacker in
  reach comes first. A blocker standing across a line of fire takes the
  shot when a gun picks a target. A gun then keeps its target while it
  can still hit it (`GunProcess::process` searches only when it has
  none), until a tower is placed (`BlockerType::notifyPostPop` calls
  `newBlocker`, with `blockerWouldBlock`).
  Every enemy cannon whose lane already points at the tower and has its
  target farther off turns on it, and so does every enemy archer that
  can reach it and has its target farther by weighted distance (any
  target but an attacker), but only an archer within four cells of the
  tower's centre: the original holds the squared distance against
  `maxArcherRange`, the longest archer reach (16), unsquared.
- **Shot damage** (`madeShot`). A hit deals the type's
  `hpPerSec` times the time since the gun last fired, counted in eighths
  of a second; the first shot after more than 30 seconds (or a gun's
  first) deals three seconds' worth. A miss, or a change of target
  (`changeTargetSid` calls `missedShot`), restarts the clock. A
  splintering shot's pieces deal what the shot dealt. After each shot a
  gun waits its type's `delayBetweenShots` (`GunProcess::fire`; TypeStruct +0x4C, 0 unless set): five seconds for the Sun
  Cannon, one for the Lightning Tower. Before that the gun plays its
  fire animation (`GunProcess` state 5, `newGunAnim`), which lets the
  shot go on a frame flagged 0x4000 and ends on one flagged 0x8000
  (`RookFireAnimProcess::process`), each class at its own
  pace: the Sun Cannon lets go at once and ends 0.07 seconds later; the Lightning Tower does both at once; the
  Thunder Cannon steps its nine frames at 0.5 seconds each, lets go 3.5
  seconds in and ends an eighth of a second later; the Ice
  Cannon cycles three frames at 0.08 seconds, letting an icicle go on
  each last one through four-second bursts; the Crossbow
  winds back through five frames at 0.2 seconds and lets go 0.8 seconds
  in; and the Sun Disc Thrower spins its disc up from 180
  degrees a second, gaining 180 a second, slows from half a turn before
  the throw, lets go four turns on at 30 degrees short of the target's
  bearing (about three seconds) and ends once slow and near rest
  (`SunArcherFireAnimProcess::process`; stepped each tick in
  `disc_spin`). So the Thunder Cannon fires every 3.6 seconds, the
  Crossbow every 0.8, the Disc Thrower every five to nine. A new target
  starts the animation over (`changeTargetSid` calls `killAnimProcess`).
  A Sun Cannon turning to another lane first raises its barrel, turns
  and lowers it, 0.2 seconds a step through `sunCannonNextFrameTable`: 1.8 to 2.6 seconds. A Crossbow swings the shorter way
  through its twenty orientations (`windArcherOrientationAngles`: every 22.5 degrees about north and south, 15 about east and
  west), 0.1 seconds each, starting from the way it was built to face
  (`WindArcherRotateAnimProcess`). Aimed units (a `saveFrame`
  shooter or blocker) are turned with a right-click while being placed,
  as in the original, and forts give them their saved frame.
- **Explosions and Salvage** (`ns_unit_explode`). A
  destroyed shooter (`archer` and `cannon` groups) or Temple explodes a
  tick later: every unit within half its width and one cell takes half
  its maximum hit points and one more (a Temple, 400), and may go up in
  turn, a chain reaction. Anything that goes but a moving unit, destroyed
  or Salvaged, crumbles cracked bridge within two cells and cracks normal
  bridge there; hard bridge holds. Salvage does not explode, and gives back
  a quarter of the cost, scaled by the hit points left and nothing below
  half ("Salvage gains N" on the info gump).
- **Nimbians** (`dude.type`, the original's `Dude.cpp`; `ns_sim::dudes`).
  A Workshop, Outpost or Temple destroyed by damage lets five of its
  little people out, a balloon two, the Bulf three, and any other
  emplacement, walker or Aerial Attacker one; the Golem, Crystal Crab and
  two Aerial Attackers none (`populateOrFlee`, called by
  `DamageableType::notifyPostDestroy` when the destroyed-by-damage bit
  0x100000 is set). They come out a tenth of a second apart
  at random points of the footprint, a tenth of a cell in from its
  edges. With more than twenty about a building lets out half as many,
  and there are never more than thirty (`dudeList`). Each
  walks at a cell and a half a second to the nearest Temple, Outpost or
  Residence of its side, to the cell above the middle of its top row
  (`getTopCenter`, rounded up by the path search), and
  goes in. With no home or no way there it looks again every two
  seconds and is gone at the sixth look (task 0x5103). An
  explosion within four cells (`makeKaboom`: a missile
  landing, except the Ice Cannon's; a Spell striking a unit; a unit
  caught in a blast) sets it alight. It runs home at twice the pace and
  burns out 7.2 seconds later (task 0x5107: five seconds, then looks a
  fifth of a second apart until the eleventh), its fire dropping sparks
  (`Burning`: one fire for a `guy`, six to ten points
  climbing up and to the right from a pixel of the figure; each lets a
  spark go when a draw up to 1.4 is under the frame's time; a spark
  rises two pixels a second for four to nine seconds, five pixels in
  eight colours from yellow to orange (`ColorLine` (255, 115, 7) to
  (255, 245, 117), 2.4)). Ground falling away under one ends it; so
  does a building set down on it, after two seconds. They hold no cell
  and nothing targets them, so they draw from a random stream of their
  own and stay out of the checksum: the battle plays the same without
  them.
- **Cracked bridge pieces.** A piece is cracked when it forms in the
  Production Window (drawn with the `bridge` type's `cracked` frames) and
  turns solid after six seconds there (`setTimer(60)` in tenths of a
  second); a cracked piece lays cracked
  bridge, which careful Transports shun and the next explosion nearby
  crumbles. Computer players wait for their pieces to turn solid.
- **Bridge strength** (the bridge scan, each tile once in
  ten seconds). Each bridge cell is a tile with a strength level from 0
  to 7 (bits 3-6 of its record's value word). A fresh piece stands at 7
  and a cracked one below 5 (the cracked art, `adjust`). A cut bridge stands until the scan finds it.
  Then a fragment whose ground graph has fewer than five cells (the
  graph's size) falls at once. In a larger one each tile
  is handled in its turn. The scan is a cursor over the server records,
  6000 to 14000, a tenth of them a second and from the
  first again every ten seconds: a tile's moment comes with its record
  number. Records come off a queue (`BaseSquid::allocate` and `free`),
  ascending at first, and a freed one joins the back; every island cell,
  unit, building, bridge tile, weapon's `noIsland` ground and rune takes
  one, an Altar two (the dais and the `altar` that holds a captive);
  missiles, explosions and crystals lying about are each client's own
  records below the server's (`BaseSquid::create` flag 2), which the scan does not reach.
  The scan passes over records that are dead, free or not on the map
  (+0x0B bits 0-2, `isDead`, `isFree`, `isVoid`) and display-only pieces
  (+0x23 bit 0, set for the Production Window's pieces).
  Neither kind exists in the port. A hardened tile (its `hard` frame, the
  variant's 0x40000000 bit) starts nothing.
  What a tile is joined to (`ConnectionFinder`'s test) are the surfaces in the eight cells around it, in rows
  from the top: island ground, which a bridge treats as open all round,
  and bridge tiles. Each side must be open towards the other along the
  main axis between them, the vertical one on a tie (`canConnect`; `getDirTo`; the side table). Buildings are not surfaces, but a weapon or geyser
  dropped over the sky stands on `noIsland` ground it makes under
  itself (`tryCreateCanon`), which counts as island
  ground. A cell under a `blocking` building (spot flag 8) does not
  count. The ground graph is these joins, with island ground joined to
  the island ground beside it. A tile joined to
  nothing loses a level (`adjust(1)`). Otherwise a tile
  starts a chain if it is a T-junction (frame letters B-E) with two open
  sides dangling, or a corner or straight (F-K) with one. A side dangles
  when nothing the tile is joined to lies beyond it
  (`BridgeType::isOpenInDir`). A jagged end (L-O)
  always starts one, a crossing (A) never. The neighbour walk adds the bridge tiles the tile is joined to and goes on
  through crossings, T-junctions and corners. A straight tile or island
  ground ends the walk. An end next to the start marks the chain as
  found and is left out of it. So is an end one step further, when the
  start's neighbour had at most two pieces joined. Further out, an end
  joined to at most one piece marks the chain as found, and other ends
  are left out. A found chain is set one level below its weakest member.
  So a cut straight bridge crumbles from its cut end: the end tile loses
  a level a scan, cracked after three, fallen after seven, about a minute
  later, and the next tile, handled after it in the same scan, becomes
  the end. A weakened junction drags the tiles it leads to down faster.
  A hardened tile in someone else's chain goes down with it: the Bridge
  Harden Spell only swaps in the `hard` frame and leaves
  the level. A tile keeps the frame letter it was laid with: its
  canon's, turned with the piece, or a fort's saved frame line (which
  also gives the cracked and `hard` variants). The tile does not take a
  new letter when a piece is laid beside it, and is drawn with that
  letter. Point Blast, Devastation and Decimation
  (`BombExplodeType::effectSid`)
  take the bridge tiles row by row. A tile whose centre lies within the
  blast's radius (the bomb type's `range`) less half a cell is
  destroyed. One within half a cell beyond the radius breaks
  (`bridgeBreak`): a straight tile
  becomes the jagged end (`L`-`O`) that keeps its side away from the
  blast, as a new record at level 4 (`brCRACK - 1`), when that side
  still joins something; otherwise it is destroyed. A hardened tile
  takes the level but keeps its frame, and is destroyed only while its
  graph is small (`BridgeType::destroy`: fewer than
  five pieces and not held by an island). Buildings on a cut bridge
  stand until their cells fall. The port keeps the level as the cell's
  hit points, one level per 42 857.
- **Laying bridge.** A piece goes over open sky only, and one of its
  tiles must join, by its letter, a surface of the player's in the same
  ground graph as his home (`isLegalDrop`:
  `ConnectionFinder` over each tile of the canon, then
  `isConnectedToGenerator`). A bridge cut off from
  home can not be built on until it is joined again. Each tile is drawn
  with its letter and its canon's variation digit (1 or 2), the cracked
  frame ten above it and the `hard` frame 20 (`setBridgeCracked` and
  `setBridgeNormal`); turning a piece
  keeps the digits (`CanonDecoder::getNext`).
  Computer players prefer pieces that leave few open ends.
- **Blockers and fences.** The Wind Tower (`windBlocker`) cannot be hit
  from the side it faces, the Vander Tower (`thunderBlocker`) by aerial
  units, and the Ice Tower (`rainBlocker`) grows back where it fell: a
  Growing Ice Tower (`growingRainBlocker`, made in
  `BlockerType::notifyPostDestroy`) stands there,
  steps through its 14 frames one each 40/14 seconds, and is the Ice
  Tower again at the thirteenth, 37.1 seconds later
  (`GrowingRainBlockerType::regularCall`). It has no hit
  points, so no shot harms it meanwhile; lost with its ground, it does
  not come back. Two fence posts of one type and owner
  facing each other east-west or north-south within `range` make a field
  one cell wide: the Barricade's (`sunFence`, `fenceShield.type`)
  stops enemy shots entering it, the Lightning Fence's harms enemies in it
  at its strength, and the Ice Fence's kills enemy walkers and flyers.
- **Unit specialties.** The Ice Cannon's shot throws shrapnel at the
  nearest other enemy within a cell 80% of the time (missile retarget); the Cloud Floater is hit only one shot in five
  (`chanceToMissCloudFloater`, 800 in 1000); a moving Crystal Crab steals cargo or a captive from an
  enemy transport beside it; the Dust Devil (`windFlyer`) lives
  20 seconds, is followed at once by the next and cracks the bridges it crosses; the
  Man o' War (`rainFlyer`) prefers Ground Transports and is refuelled by
  a kill. In multiplayer an own Battery above half health can be set off
  ("Meltdown!", greyed out otherwise; handled in `bomb.cpp`): whatever stands within 4 cells plus half its
  width takes 100 hit points, and bridges fall and break as under a
  bomb of radius 4.
- **Range display** (`range.type`). A selected
  weapon, and one being placed, shows its reach in sparkles: four
  flowing lanes for cannons and fences, a ring for the rest (the
  Crossbow's cut to its arc).
- Missions' `aiOff` and `aiNoTemple` (per player `ai<N>Off`,
  `ai<N>NoTemple`): an idle seat, and one without its Temple.
- Missions' `AiParameters` (read by
  `TutorialMission::setParams`; unnumbered `ai...` keys
  first, then `ai<N>...`): `TimeBetweenMoves` is the seconds between a
  computer player's placements (bridges, drops, production, buildings go
  through `Brain::act`, which sets the next at `frameTime +
  timeBetweenMoves`; default 3), while its orders to walkers go out at
  once (`actInstantly`; the port looks every second), `Collectors` the Golems it
  keeps (3), `GeyserAttachments` the geysers it bridges to before it
  heads only for the enemy (3), `MaxInHand` the bridge pieces it plays
  from (4). `Ability` clears bits by name (`"!NAME;..."`): `BUILD_BRIDGES`, `COLLECT_STORM_POWER`,
  `USE_PRIEST_TO_COLLECT`, `STOP_COLLECTING_FROM_DANGEROUS_GEYSERS`,
  `CAPTURE_ENEMY_PRIEST`, `SACRIFICE_ENEMY_PRIEST` and `BUILD_DAIS` gate
  the matching behaviour. The rest, as the demo's `Brain` uses them:
  - `FOCUS_ON_THINGS_THAT_ATTACK_BUILDINGS`: an enemy unit whose shot
    hits a building is remembered (`brainReportDamage`, `addHate`:
    at most 20, none with the bit off); hitting it is worth
    100 more to a drop.
  - `BUILD_BLOCKERS_WHEN_BUILDINGS_HARMED`: a hit building makes the
    next drop a blocker if one is in the Production Window, else the
    harm is let go (`pickNextDrop`).
  - `ATTACH_TO_ENEMY_ISLAND`: off, `attachedToEnemy` says
    it is joined already, so no bridge goes for the enemy Temple.
  - `CONCENTRATE_FIRE`: the enemy a weapon was laid against is worth 50
    more to the next once it is down to half health (`manageAttack`; `getTargetValue`).
  - `ENCIRCLE_ENEMY_ISLAND`: a drop with nowhere to go sends the bridges
    to one of eight points on the edges of its home, level with its
    middle or with the middle between the two homes (`manageAttack`).
  - `REPEAT_SUCCESSFUL_DROPS`: the last weapon again on its other best
    spots, four times in five when it was laid against a remembered
    attacker, three in ten while none is remembered (`pickNextDrop`).
  `aiMoneyRechargeRate`, in two mission scripts, is not read by the
  retail game (it has no such key; the field stays 0), so it does
  nothing here either.
- **Computer players** are the original's `Brain` (`ai.cpp`; the demo
  build names it, and the retail one has the same code and trace
  strings), ported manager by manager in `ns_sim/src/brain.rs`. Every
  frame `runAi` takes a look at the board
  (`initTransientVars`): it has enough transports with `Collectors` of
  them (one while no geyser is joined), enough geysers with
  `GeyserAttachments` (at least one) joined that still hold crystals,
  and is ready to attack with enough geysers and Storm Power above its
  costliest Knowledge plus 1200. Its mode: bridge for the enemy Temple
  (ready, and not joined to it yet), join geysers (short of them, or
  not ready), bridge to a spot it wants, or else spread out. Then, in
  order:
  - `makeCollector`: a transport of its Knowledge on a
    random spot of its home (20 tries).
  - `manageFactories`: a new Workshop's slots get the
    first Knowledge of its alignment not yet in the Production Window;
    a Workshop below level 2 whose alignment has Knowledge still out of
    production is Upgraded once it has its transports and 1200.
  - `managePriest`: with an Altar he stays by it and
    sacrifices a captive brought there; else he raises what
    `getNextBuildingType` names, an Altar once an enemy
    Priest lies captured or one Workshop for every four kinds of unit
    of an alignment it knows, on the spot of its home farthest from the
    enemy (`BuildCheck`), and then lays nothing for 20 s; short of
    transports and Storm Power he carries crystals himself
    (`USE_PRIEST_TO_COLLECT`).
  - `manageAttack` with `pickNextDrop` and
    `findEffectiveSpot`: it takes the Production Window's
    units in turn (each of an aimed Cannon's four aims), scans the
    board a slice a frame (1000 cells) for every spot off the end of a
    bridge (and, for towers and Generators, on its own ground), and
    values each by what the unit would hit from there
    (`getTargetValue`: 10, a tower 5; +5 a Priest, +6 a Temple, +8 an
    Altar, +400 a transport carrying a Priest, plus the target's damage
    a second; halved for any but its enemy), a tower by the guns it
    would draw, a Generator by how near it lies to a spot that wants
    Energy. It keeps the best spots (up to 30) and lays the unit on one
    of them at random. A best spot that Energy does not reach goes on
    its list of dry spots, which the Generators then make for
    (`getBatteryValue`, `addFakeBatteryToDrySpotList`; what the Brain
    itself wants Energy at asks for two Sun, the original's `"ss"`).
  - `manageBridges`: by mode, at the enemy Temple, to the
    unjoined geyser nearest home (`attachToGeyser`; one it cannot reach
    is let be for two minutes, or 40 s when there is no other), to the
    spot it wants, or out from a random edge of home or of a recent
    Generator (`attachNearRecentDrop`), with the piece in hand (at most
    `MaxInHand`) that brings its ground nearest.
  - `manageCarriers`: one transport a turn. One goes for
    a fallen enemy Priest (`CAPTURE_ENEMY_PRIEST`; after a loss the
    next waits 30 s) and takes him to the Altar; the rest carry crystals
    from the joined geysers, shunning one where a transport died
    (`STOP_COLLECTING_FROM_DANGEROUS_GEYSERS`).
  As in the original, a computer player's Storm Power is the budget its
  choices weigh, filled by its crystals: it lays its units, bridges,
  buildings and Upgrades free (`layPiece`, pays nothing;
  `makeCollector` pays for transports). The port does three things its
  own way: the piece search behind `guideBridge` (the original's
  `BridgePlacer`); a comparison with the last frame, which stands in
  for `reportSid`; and the Priest's walk to a site and the laying of
  the building, which the port's `Raise` does together. Where no Altar
  fits, the original salvages a Workshop; the port's Sell takes no
  Workshop, so the Priest waits. Human seats on autopilot (the port's
  own feature) keep a simpler strategy (`ai::advise`).
- Computer opponents.
- Lockstep multiplayer with desync detection, peer to peer (see Network).

Not yet implemented:
- **Battle maps.** A player's home is the square two-by-two piece
  (`FGIH`) grown from the seed in his profile (`home=` in `profile.ini`,
  made from his name's hash and sent with his Knowledge), with the
  buildings kept on it (see Profile). That square holds the human's
  buildings in 18 of the 23 shipped forts. Five missions give him
  another shape, which they load from their forts ("The War Begins",
  "Dissolved Alliance", "Fragile Fortune", "Thundering Power" and the
  demo). A new multiplayer fort gets the same square: when there is no
  fort file, the original makes an "Unnamed" fort whose
  one territory record is shape 7 (`FGIH`), unrotated, at chunk (1, 1),
  with a seed drawn from 1 to 254. The port takes that seed from the
  name's hash instead. A fort keeps that one territory, as the released
  game's did. The only way the client adds an island is the Edit menu's
  "Add Island" (`makeEditMenu`: the badge window,
  `BadgeGump::handleEvent`, placing a badge's island on the
  14 by 14 chunk map through `IslandBuilder::createNewIsland`). That menu exists only in edit mode, reached
  from the start screen's Edit button, which only `mayEditMissions`
  shows: the mission editor, not play. A battle only re-saves the fort's
  own territory records (`FortData::updateTerritory`) and
  never adds one; the server's fort packet hands back the player's own
  fort file (`handleFortDataPacket`); badge counts come
  only from it (`interpretBadges`), and all 23 forts on the
  disc have an empty `Badges` section. The manual likewise has nothing
  carried between battles but the island's Level, Rank and an upgraded
  Altar. Of
  the nugget
  placer's options, the port counts every seated player for n, and
  takes "free ground" as island ground with no building, bridge or edge
  farm on it (the original's cell flags other than ground are not all
  named). It also leaves out the marker entities the placer can reuse,
  which a battle map does not have.
- **Bridge strength.** The original's
  walk only keeps from stepping back to the tile it came from. Where
  junctions join in a loop (four corners in a square, say), it recurses
  until the program's stack overflows. The port stops at the loop and
  goes on. A fort saves a bridge tile's frame line but not its level,
  so the port lays a cracked one at level 4, as every other crack does
  (`setBridgeCracked`: `brCRACK - 1`).
- **Walkers.** The route and its timing are the original's, kept to the
  simulation's 20 ticks a second (what a step overruns carries into the
  next leg straight on; a turn spends it). The original marks the
  ground record under a building's side column. Battle ground is one
  `isle` record a cell: the island builder turns every ground mark into
  `x` before it makes records, and `isleBig` only appears
  in an interface view. So marking the cells is the same.
  A carrier sent to a geyser or home walks to the middle of the side of
  the footprint facing it (`CarrierType::goToGeyser` and `goToHome`, with `BoardCoordRect::getClosestPoint`: the farther axis from it to the footprint's centre decides,
  north or south on a tie), a cell of the footprint's walkable edge; the
  home is the nearest by that point (`SidList::getNearest`). Should
  another walker stand there or the cell be out of reach, the port's
  carrier takes the nearest free cell beside instead, as the original's
  walkers can share a cell and the port's cannot. A pickup (a crystal
  on the ground, an Obelisk, a fallen Priest: `getPickupableSid`, genus
  0x20A000) is walked to on its own cell, as the original paths to the
  point itself (`handleRequestMoveCarrier`). A carrier
  with a captive sent to an Altar walks to its platform, the middle of
  the seven by seven at the end of its way in (`getBestAction` moves the
  click there; `DaisType::getPlatformPos`: the
  position less 3), and the captive is chained where its path ends on it
  (`notifyEndOfPath`, `onPlatform`). The port also sends a
  carrier there by itself after a capture, to the nearest free Altar.
  `DudeType::walkTo` and `getTopCenter`
  are the Nimbians' alone.
- **Knowledge and Ranks.** The profile is local: nothing checks it, so a
  player can edit his `profile.ini`. An Upgraded Altar stands where it
  was built on the fort, kept with the fort's buildings, as the
  original's did (the upgrade is made on that dais: `DaisType::startUpgrade`, from `notifyRuneBuilt`). Only a player with a level
  but no kept Altar (no fort record, or a computer player) gets one at
  the port's place, the lowest free one on the home island. The spell weights are
  read from the code; Spell reach comes from each `bomb` type's `range`.
- **Player statistics.** Games played and won are kept in the profile,
  but other players' counts and reliability ratings came from the
  original's metaserver and do not travel; the player page lists live
  match data and the Rank instead.
- **Combat details.** Computer players try each aim of a lane weapon at
  every candidate spot and keep the one worth most (`findEffectiveSpot`). A Crossbow's turn cut short
  by a new target counts on from where it was headed; the Sun Cannon's
  turn (below) takes the original's direction numbers to
  run from north clockwise, as the port's do. The Ice Cannon's icicles
  fall due every 0.24 seconds and go on the tick they come due (five
  in 24 ticks). A gun with
  nothing to shoot looks again in 0.4 to 0.6 seconds (`GunProcess`
  state 1), drawn apart from the world's random stream.
- **Production details.** The Storm Power Stream's tail takes its
  particles at two each twentieth of a second (the original, two each
  frame drawn) and a hash for its random scatter; where the original's
  sort leaves palette entries equal, the port keeps their order.
  Construction speed comes from `constructionRate`
  (maxHitPoints / (rate x 10) seconds, 1 to 20).
- **Front end.**
  - The Serenisphere runs on a server of the port's own protocol (see
    Network), so it cannot meet the original's servers or the later
    community ones.
    There are no Levels or reliability ratings: everyone is Level 1.
    Ranks and Knowledge travel with each player's profile. The Knowledge
    option (Individual/Shared) travels with the battle but changes
    nothing, as in the retail game: its byte (`globalBattleOptions[2]`) is never read there. The options block is only copied
    in, sent, listed and
    searched for excluded units; the other options' bytes
    are read directly. Generator Range is in
    cells (14, 22 or 30), as the original's `manaReaches`
    measures it (for Generators and Temples, from
    `ManaGroup::countMana`; the demo's symbols name them): a
    source reaches a unit when the squared distance to the unit's
    centre is under the range squared plus `((width - 1) * 0.7071)`
    squared, so a three-wide unit reaches about 0.07 cells farther. The
    source's point is its far cell less half its footprint, half a cell
    up and left of its middle, so Energy reaches half a cell farther up
    and left than down and right. The range ring is drawn around the
    middle, as the original's is (`ManaDisplayProcess`). Under `superAlly`, 1 in the released `d/setup.cfg`
    ("allied players get to share each other's energy and build on each
    other's islands"), the Temples and Generators of a player who has
    allied with you give you Energy (`countMana`),
    and you may build on his ground (`isLegalDrop`);
    the port reads the switch from the file (on when it is missing).
  - The player islands: the original's `metaDebris` art (`island.gif` #0)
    is not in this disc's `_shapes.shp`. The plain island `P09` with its
    stalactites stands in, at 0.6 scale.
  - `setup.cfg` names start-screen backgrounds (`nsisles.gif`,
    `nsstart.gif`) that are not on the disc.
  - A Tell page's size and place follow the retail `TellGump` (`tell`
    asks for no width or height): the
    text starts as wide as the button row and grows 20 pixels at a time
    until it is no taller than half its width (should its height not
    change for over 50 pixels, back to where it last did, the page
    keeping the width reached), bounded by the screen less 80; beyond
    640 by 480 it is at most 600 wide with its text half as tall,
    scrolled. The page is 40 wider than that width, the text centred
    across it, and the page centred on the screen, or in
    the board's view for a page without a parent gump.
    The fit measures each line with the same GDI Arial layout that
    draws it (`gdifont::measure`: B + C glyph widths, word wrap, cell
    heights); only where GDI is missing (non-Windows builds) are line
    heights estimated.
  - The six tutorials' scripted steps are run
    (`crates/ns_game/src/tutorial.rs`, whose module notes list each
    page's condition for tutorials 3-6). F8 shows the current page.
    - "Bridge the Gap":
      - F4 leaves page A (a bridge piece picked there brings up
        `NoBridgeYet`);
      - 8 and 19 bridge cells leave B and C, and C makes three geysers on
        islets around the home;
      - D waits for one to be attached;
      - E and F wait for 200 and 600 Storm Power: the Priest's first
        crystal, and his third.
    - "Secret Workshop":
      - A sets Unit Rate fast and Generator Range short, and waits for a
        Temple;
      - B allows the Sun Workshop and waits for one;
      - C waits for the Disc Thrower in the Production Window (selecting
        the Temple there brings up `NotVortex`);
      - D, E and G wait for 1, 2 and 4 Disc Throwers;
      - F waits 4 seconds after the Temple is selected;
      - H waits 2 seconds after a Salvage.
    - "Capture the Priest", "Tactical Combat", "Subtle Defense" and
      "Air Transport" teach
      Knowledge, allow the Altar, watch the enemy's weapons, crystals,
      Spells and Sacrifices as their scripts do; "Subtle Defense" warns
      once when your Temple or Workshop falls.
    - Every tutorial is also played through in tests with game commands
      only (no state edits), as a player would:
      - `bridge_the_gap_played_with_commands`;
      - `secret_workshop_on_its_map`;
      - `capture_the_priest_played_with_commands`;
      - `later_tutorials_played_with_commands`, whose driver for 4-6 raises a
        Workshop of the needed alignment, places Stone Towers in the Thunder
        Cannon's line, aims Crossbows, reads an Obelisk, casts Devastation
        by the enemy Priest and carries him to the Altar.

      Each reaches its last page. Only the in-game clicks (selecting the
      Whirligig Base or the Temple) are given as cues.
  - Technical Help is drawn in the game's page window, not in a WinHelp
    window, and has no Index or Find tab.
  - The start-screen marble `K00` cannot be drawn faithfully (see
    above), so the buttons use `A01`.
