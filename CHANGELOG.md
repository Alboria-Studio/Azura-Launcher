# Azura Launcher changelog

What each launcher release brings, newest first, as players see it: the launcher shows its own
version's section once in Play after it is installed or updated, and the release scripts publish
it as the update's notes (`scripts/release-common.sh`). Bumping the version adds its section, and a
release without one fails. One list item (`- `) per change, in English; an item may continue on
indented lines.

## 0.8.2

- Double experience for the holidays, until 6 January, for players signed in to an Alboria account.
- Your progress is kept in your Alboria account: experience, medals, unlocks and your Horde and
  Beast records follow you to another computer. On a shared computer each account has its own save.
- If this computer has an older save of another progress, the launcher tells you and lets you choose
  which one to play.
- macOS: no level starts without its shaders. The game knows those of every campaign chapter and of
  every Versus, Horde and Beast map, and has them ready before you go in. The first visit to a level
  can take from one to several minutes, and the next ones are quick.
- macOS: the launcher prepares the game's shaders while it is open, so that those first visits are shorter.
  You can turn it off in Settings, and it pauses on battery.
- Windows and Linux: no level starts without its shaders either. This is new there. If the game closes by
  itself while it prepares them, start it again and it goes back to the old way. Please tell us how it runs
  and which graphics card you have.
- Online matches start once somebody is ready to play. The others have 60 seconds more to finish
  loading, and join later if they need longer. In the campaign everybody waits for everybody.
- The loading screen says when it is waiting for other players, and you can leave that wait by
  holding a button.
- macOS: an online match no longer slows down or drops you when another window covers the game.
- Fixed a case where the game kept loading for good while it saved a checkpoint.
- Horde and Beast end with our own match summary, with your records, as Versus already did. So does an
  offline match you leave.
- The statistics show what your last match changed, in Versus, Horde and Beast.
- Horde and Beast online: a notice that waited for the other players no longer stays over the menu.
- Online: when the host of a public match leaves, the match goes on with another player as its host, and
  Horde and Beast keep their difficulty. When the host of a private match leaves, the match ends for
  everybody.
- Online: if the host leaves, those who stay keep the experience they had earned, in Versus, Horde and
  Beast.
- Online: players can join a match again after its host has changed.
- Online: when the host leaves for good, your match summary opens with what you had played, and only then
  the game says that the room closed. In Horde and Beast it did not say it.
- Leaving a match costs nothing you had earned before it: only what that match gave.
- Online: players who arrive while a match loads get into it, friends can join a host whose match ended
  early, and a guest whose connection was cut gets back to their party.
- Fair play: the host of a match can no longer write what it wants into another player's save.
- The game's log, which you may share when you report a problem, no longer names other players.
- Saves: a copy of every file is kept, and a damaged one is put back by itself.
- The main menu and the F1 menu can connect you to Alboria again without restarting the game.
- Quality mode: the resolution goes back up when there is time to spare.
- Ultra: lamps are white again and shadows are easier to read.
- Closing the game no longer hangs at times, and settings you have just changed are saved first.
- The empty gun's sign shows only when the weapon has nothing left, also while you aim.
- Horde: the screen shows the right wave after wave 10.
- Horde and Beast offline: a downed player bleeds out, as in the original game.
- Arcade: the mutators chosen in our campaign screen reach the match.
- New installations keep Performance mode after the first start. If yours was turned to Custom by itself,
  choose Performance again in Options, Video.
- The loading map shows places from the whole saga, in random order, with its geography corrected.
- Spanish, and other languages, address you in one form everywhere in the launcher and in our menus.

## 0.8.1

- Loading the last checkpoint no longer leaves the loading screen covering the game for minutes.
- Windows and Linux: the first time you visit an area, the game no longer freezes for long while it
  prepares shaders. Some objects may be missing or look black for a few seconds instead.
- Quality mode: no more straight edge in the sky above the garden wall in the prologue.
- Lamp highlights now fade in and out as you move, and shading no longer darkens for single frames.

## 0.8.0

<!-- Comments in this section never reach the notes: the launcher and scripts/release-common.sh
read only "- " items and their indented lines. They record why some changes have no item. -->

- Steam Deck and Steam Machine: Options, Video has a Mode row, as on a console: Performance, at 60
  frames a second, Quality, with the best look at a lower rate the screen shows evenly (30 at
  60 Hz, 45 on the Steam Deck OLED's 90 Hz screen), and Custom, with every row by hand. Each device
  starts from a profile of its own, and steps its look down by itself when it cannot keep the
  mode's frame rate. On the Steam Machine, Performance draws at 1280x720 and scales it up to the
  screen. Other Linux and Windows computers keep the graphics presets.
<!-- No dynamic resolution claim for the Deck and Machine: Vulkan's dynamic resolution needs
gfx = hle (dynamic_resolution_supported_ in the Vulkan command processor), and gfx defaults to pm4
off macOS (REX_GFX_DEFAULT in the hle-gfx patch); the console modes do not set it. Reported to the
orchestrator on 2026-12-12. Restore the claim if a fix makes the modes run hle. -->
<!-- Card 494, #578 (a557d0f). The PR says "scaled to the screen" without naming FSR, so the item
does not either. The Machine's 1280x720 holds while it has no dynamic resolution (pm4): once card
493 lets it run gfx = hle, it goes back to 1920x1080 by itself and that sentence goes. Costs on
the devices are extrapolated from the M4, not measured: test2 asks for them. -->
- macOS: the same Mode row replaces the presets: Performance at 60 frames a second, Quality at 40
  on a 120 Hz screen (36 at 144 Hz, 30 at 60 Hz), and Custom, which keeps the presets and every
  row. The modes start from your chip and learn from how it really runs. Changing a row a mode
  sets turns it to Custom from the mode's values.
- macOS: on chips with room to spare (M4 Pro, M4 Max, M5) and a screen that shows 90 evenly,
  Performance may try 90 frames a second, and Quality 60 once Performance's 90 holds. The Mode row
  says "on trial" until the rate is confirmed, and the game goes back to the safe rate by itself
  if it cannot keep it.
- macOS: dynamic resolution: in the modes, the scene is drawn at a lower resolution while a frame
  would be late and goes back up when there is room, with the interface always sharp. MetalFX
  upscales from whatever size each frame was drawn at.
- Windows and Linux: the game's shaders are now translated by our own shader compiler, XSC, as on
  macOS. This is a trial for this version: if you see wrong colours, missing objects or stutters
  that 0.7.6 did not have, send the game log with Report a problem.
<!-- No item for #557 (1920x1080 drawn at 3/2 on Vulkan): it applies only with gfx = hle, which a
Windows or Linux player has only by editing azura.toml; with the default pm4, 1920x1080 is still
drawn at 2560x1440 and scaled down. There is no technical section in this file to move it to. -->
- Weapons fire at the Xbox 360's rate at any frame rate. Above 30 frames a second the Lancer, the
  Retro Lancer and the Hammerburst fired faster (the Lancer about 10% faster at 60), so online the
  player with more frames did more damage. Taking a weapon out now takes as long as on the Xbox 360
  too.
- The original game's look is the floor of every setting: the game's own depth of field, dynamic
  shadows, ambient occlusion, bloom and lens flares are always on. Their rows offer Original and our
  enhanced levels, with no Off, and anisotropic filtering offers Original, 4x, 8x and 16x. Settings
  that had one of them off start with it on.
- Fair play: no effect lets you see more than the original game through fog, dust, smoke or the
  dark. In Versus, Ultra and Enhanced no longer show outlines through a settled smoke grenade
  cloud, and ambient occlusion no longer darkens the sandstorm's dust or shows through smoke.
- Smoke grenades: with Particle volume on, the cloud is a lit volume with depth and billows that
  takes the game's own light, so it no longer brightens dark places. Outside Versus, shots and
  blasts open holes in it that close by themselves.
- The graphics presets set what they say, every value a row announces can be chosen, and the rows
  stay editable after choosing a preset.
- Frame rate limit: 40 is a new choice, and on a 120 Hz screen its frames are now evenly paced.
- Shadows: the shadows of characters and moving objects no longer crawl at their edges, and soft
  shadow edges near buildings are no longer noisy. Contact shadows are removed: they drew a dark
  patch on the ground that changed shape as the camera turned.
- Indirect light no longer draws blue squares or a halo around bright lights, such as Marcus's
  armour lights.
- No more square blocks in the sky with our clouds on Ultra.
- The steam at the start of act 1, chapter 2 is thin again with Particle volume, instead of a dense
  white fog.
- The cinematic of Prescott's disc no longer flickers.
- HDR: no grey outline around icons such as the damage indicator over a bright sky. macOS: HDR
  costs less, and nothing while the window is on a screen without HDR.
- The progression card at the end of a match fills its experience bar from where you were, level
  by level, and shows what the match brought.
- Player builds no longer carry our development tools, such as reading the game's scripts or
  opening menus directly: they exist only in our development builds.
<!-- Not an item, on purpose: skip_intro_movies is gone from player builds (card 466, #574), but it
never existed in 0.7.6. It came in during this cycle (#520/#521, Debug section, off by default,
not set by the launcher), so for a player upgrading from 0.7.6 the intro movies play as before. -->
- The game's small colour tables are drawn at the console's own size, as on the Xbox 360. At a
  render resolution above the console's, such as 1920x1080 on Windows, 2560x1440 or 4K, this
  removes the red light over act 1's nightmare, the extra red in Sandbar and Thrashball, and the
  green tint in cutscenes at three times the console's resolution, such as 4K.
<!-- Card 435, #577 (0534679). Measured by its session: on Windows's Vulkan path (pm4) 1920x1080 is
drawn at 2x and covered; the 3/2 scale is unchanged.
Cards 487 and 407 (green tint at 3x, in play and in cutscenes) closed without a PR of their own:
#577 fixes them; checked on Metal and on Vulkan over MoltenVK, not yet on an NVIDIA card. Off switch: guest_scale_lookup_targets.
The test2 known issue of card 495 (black blocks on the Sandbar tower) is fixed by #580; it has its
own item below. -->
<!-- No item, on purpose: card 475 (#575, float24 depth on Metal) fixes an option that is off by
default and in no menu; card 464 (#576, our SSAO and the effects before the game's fog on Vulkan
with the game's AO off) needs the game's AO off, which since card 457 only development builds can
do (ClampOriginalFloor). Neither changes what a player sees. -->
- Windows and Linux: at three times the console's resolution, such as 4K, the Sandbar tower no
  longer shows black blocks when you reach Sandbar after playing the campaign.
<!-- Card 495, #580. The same gap was closed in the Metal render target cache, where the tower was
already right. -->
<!-- No item, on purpose: card 493 (#606, broken Sandbar geometry at 3/2) only happens with
gfx = hle on Vulkan, which a Windows or Linux player has only by editing azura.toml (see #557). -->
- Reflections on curved surfaces, such as the rim of a hatch, follow the surface's smooth shape
  instead of breaking into flat polygons.
- Indirect light no longer draws a bright band along creases, and ambient occlusion no longer
  darkens the halo of a lamp or the wall it lights.
- macOS: reflections show again while indirect light is on, as on Ultra.
- macOS: with MetalFX, the outlines of characters and moving objects no longer flicker while the
  camera is still, and motion blur and frame smoothing follow moving objects correctly while
  dynamic resolution draws the scene smaller.
- Mode row: the modes lower the look only when frames are late for a while, never for a load, a
  cinematic or a short spike, and can raise it again in the same session. Quality keeps the fog
  with volume and the indirect light for as long as the device can afford them, and never goes
  below Enhanced. After this update, Quality starts again from its best look once.
- Local co-op: each player's HUD fits their own half of the screen, with no stray strips in player
  2's half, and each player sees their own chapter card.
- macOS, local co-op: reflections, indirect light, clouds, smoke and motion blur in each half
  follow that player's own camera, so the shadows no longer flicker and the fog over the far sea no
  longer warps.
<!-- Cards 505 and 507 closed as fixed by #609 (split screen only, one run each); Carolina confirms
them in test 3. Cards 504 (#600) and 521 (#609). -->
- PlayStation controllers: pressing the touchpad is Back, such as the Versus scoreboard, and
  Create does nothing.
- Perfect Ammo now really takes its 15% off the experience and the Arcade score.
- The game no longer crashes at start when no sound output opens, such as an AirPlay speaker that
  stopped answering: it starts silent, says so once, and the sound comes on as soon as an output
  is there.
- The game no longer crashes after changing chapters several times from the main menu.
- Updates: when a new version is out, the launcher installs it before it opens, and never shows
  itself first. If the check takes too long, the launcher opens and offers the update as usual.
- Updates: after the launcher updates itself, it also prepares the game for the new version, so
  the runtime no longer has to be updated on its own afterwards.
- The update window shows each step as its own piece of the bar, with its name and "Step N of 5",
  so the current step is clear.
- The launcher keeps a log file, to help find problems reported by players.
- Azura has its own menus, now on by default: the title screen, main menu, campaign with its save
  slots and Arcade mutators, Versus, Horde and Beast with their online, private and offline ways to
  play, Settings, the pause (one per player in split screen), Players and friends, the Service
  Record, and the message boxes. They show everything the game's menus showed, play the game's own
  sounds, and work with a controller, the keyboard or the mouse, with Azura's own cursor. Where a
  screen is not ours yet, the game's own screen still shows.
- Our own private room for Versus, Horde and Beast: the leader sets the mode, its rules, Horde's
  difficulty, starting wave and mutators, and how the map is chosen, and the party sees the changes
  as they are made. In a private Versus match where the host picks the map, the host starts the
  match with Start.
- Our own pre-game lobby: the mode and its rules, the map vote, the countdown, the teams with each
  player's level, and the loadout, with a picker for your character, weapons and their skins. In
  split screen each player sets their own loadout. The loading screen now runs from the end of the
  countdown until the match's map is in, for the host and for everyone who joined.
- Our own screens in a match: the round card and the boards between rounds in Versus, the end of
  wave card and the failed-wave options in Horde and Beast, the campaign's game over options, the
  progression card, one per player in split screen, and the match summary. Long lists of awards
  scroll. Holding Back on the board lets you pick another player to add as a friend, mute, block or
  report.
- Players and friends has a Recent players tab and a report form: say what happened, add a comment
  if you like, and block the player too.
- Multiplayer settings: the items the game once sold, such as weapon skins and characters, are
  unlocked and can be chosen.
- In-game text chat with your party and your team, in the lobby and during a match, with masked
  words. In a match, closed lines sit between the kill feed and the score, and fade after a while.
- LAN Connection: a new main menu row finds and creates parties on your local network, in a screen
  of our own.
- New loading screens: a level's load shows its picture, the act, chapter and name in your language,
  and a thin progress line. The start of the game and every return to the main menu show a hologram
  of Sera, traced from the globe in Gears of War 3, that turns slowly and names places of Sera from
  every game at random. The game's own loading screen never shows.
- At start, Alboria's short intro plays after the studio logos. From the second start on, any key or
  button skips it.
- The title screen says, in your language, that Azura is an unofficial fan project, not affiliated
  with or endorsed by Microsoft, Xbox, The Coalition or Epic Games.
- Keyboard and mouse prompts are drawn as key caps that match the controller buttons.
- The launcher upscales the game's chapter and map pictures on your computer for the new loading
  screens, once after the game is set up. Nothing it makes leaves your computer, and it can be
  cancelled from its card.
- New mutators: Deadly Restart and Turbulent Friendships in Arcade, and Straight to the Grave in
  Arcade and Horde.
- Shaders: objects, shadows and effects no longer drop out for a frame while their shaders are still
  being prepared, and a level waits at its load for the shaders it needs. The shaders are prepared
  in the background in the main menu, which shows how far along they are.
- macOS: the title screen no longer waits several seconds for the stored shaders, and a match keeps
  60 frames a second while shaders are still being prepared in the background.
- Gnasher and Boltok: reloading one or two rounds leaves time for the active reload again, as in
  Gears of War: E-Day.
- HUD: weapon names show in your language, heat bars and battery or fuel bars warn at the right end,
  a downed Versus player still counts as alive on the board, and a ridden Silverback shows its other
  weapon under the one in use.
- Split screen: both players can search for a matchmade match together, and a second player online
  plays on the same team as the first.
- Short audio dropouts in pre-rendered cinematics, at loads and during the start-up logos are gone.
- In act 4, chapter 4, the picture no longer turns darker for single frames as the camera turns.
- No more blocky noise clouds around lamps on rough walls and dull metal.
- Myrrah's Tempest no longer turns the screen into a flat grey sheet.
- macOS: with MetalFX, the top and left edges of the picture no longer flicker.
- macOS: the modes keep the frame rate first, then the full resolution, then the effects, so a mode
  lowers its look before it draws the scene smaller for long. Saved calibrations start again once.
- macOS: plugging in another screen, moving the game to it or changing its refresh makes the modes
  pick the right frame rate for it.
- Options, Video, Interface: the ping display switch now sits under the FPS one.
- Controller settings changed in the controls menu are kept after restarting the game.
- Online search: the "coming soon" Ranked panel is gone from Versus, and the screen behind the
  search no longer shows through it.
- Online: a security fix for the data sent between players when a player's network address changes.

## 0.7.6

- Online: after a short loss of the connection the game signs back in to Alboria by itself, and
  says that it is reconnecting.
- Fire, glows and smoke no longer show square blocks at a render resolution above the console's,
  such as 4K.
- Co-op: a player who joins a chapter through a room now gets their character.
- Our clouds are no longer drawn over buildings and distant scenery on Ultra.
- With the interface drawn after upscaling, the War Journal, the invite list, the scoreboard and
  other list screens show their content again.
- The killer's name no longer runs under their weapon's drawing.
- macOS: the graphics options no longer lower the frame rate while they are open.
- macOS: on base Apple chips (no Pro, Max or Ultra), the upscaling presets render at 1280x720 with
  MetalFX temporal, and frame generation pauses while the graphics card has no time left for it.
  The performance overlay shows the frames on screen with frame generation on.
- macOS: saves now live in the launcher's own folder instead of Documents. Saves in the old
  default folder are moved once, after a backup; a folder you chose is never moved. Saves has a
  Show in Finder button.
- Editions are recognised by their game image, so more editions work, including German and
  Italian. RAAM's Shadow shows its real state right after the runtime is updated.

## 0.7.5

- Testers can get builds before they are released: an Alboria account marked as a tester sees a
  Testing builds setting, and with it on the launcher also installs test builds.
- Windows: closing the game no longer ends with an error, and Prepare shaders no longer reports a
  failure after it finished.
- Fixed a green tint over the picture on some graphics cards at a render resolution three times
  the console's, such as 4K.

## 0.7.4

- Ultrawide screens: the game fills 21:9 and 32:9 screens with a wider view (Aspect ratio in
  Options, automatic by default). The HUD keeps its size, or stays in the 16:9 centre with
  Centred HUD, and movies fill the bars beside them with a soft copy of the picture.
- Windows and Linux: Enhanced and Ultra now show the modern effects (ambient occlusion,
  reflections, tone and colour, antialiasing, sharpening, fog, water and clouds), which only
  showed on macOS before.
- Reflections follow each surface's gloss: polished marble, glass, water and metal reflect, while
  wood, rock and cloth no longer shine like a wet floor.
- Ultra: the fog with volume no longer shows faint copies of the scene beside it, and the glow of
  smoke no longer comes and goes as the camera turns.
- macOS: distant floors no longer flicker with temporal upscaling.
- The end of round card shows the winning team's rounds won in modes without respawns, such as
  Warzone and Execution, instead of 0.
- Horde: fixed a load that could hang on Hotel, and the stray poisons plate before the first wave.
- Settings are no longer damaged when two copies of the game start at the same time.
- When the game crashes, it now closes with a crash report instead of freezing.

## 0.7.3

- Possible fix for the loading screen that never ends on some Windows computers: the game no longer
  asks Windows about its memory each time it follows one of its own objects, which slowed loads to
  a crawl. If a load still stops, the log now names every function the game is waiting in; send it
  with Report a problem.

## 0.7.2

- When the game stays on a loading screen for more than a minute, its log now says where each of
  the game's threads is waiting. Send it with Report a problem to help find the cause of the
  loading screen that never ends on some Windows computers.

## 0.7.1

- Ultra: distant buildings no longer look gritty or embossed. The image is sharpened once, and
  not on distant scenery.
- Ultra is no longer darker or warmer than Enhanced: it keeps the game's own tone curve, and the
  smoke with volume never darkens the view more than the game's own smoke.
- When the game stops on a loading screen, its log now says what the graphics thread is waiting
  for. Send it with Report a problem to help find the cause.

## 0.7.0

- Gears of War 3 begins its place in the Sera Collection: a new look for the game, a new HUD and
  new menus, with the original always one option away.
- New graphics presets in Options, Video: Original (the game as it was), Enhanced, Ultra and
  Custom. The first time you start this version, the game asks whether you want the new look or
  the original one.
- Modern effects, each with its own row: ambient occlusion, tone and colour, antialiasing,
  sharpening, light from the level's sun, moon and lamps on every material, lamps that glow, water
  with waves and reflections, fire that lights what is around it, drifting clouds, vegetation that
  sways in the wind, distance haze, sun rays, contact shadows, bloom, depth of field, motion blur
  per object, softer and sharper dynamic shadows, and a longer draw distance.
- Smoke, fog and clouds with volume: a smoke grenade's cloud has depth and shots leave a hole in
  it, and clouds vanish into a sandstorm.
- Imulsion and the Lambent glow and light their surroundings in E-Day's yellow: the Lambent, the
  stalks' living pods, and the Drudges' and Gunkers' imulsion shots.
- HDR on HDR screens: EDR on macOS and HDR10 through Vulkan, with paper white, peak brightness and
  highlights in the Video menu.
- Temporal upscaling and frame generation: MetalFX on macOS and AMD FSR 3.1 on Windows and Linux.
  When the game is drawn below your screen's resolution, temporal upscaling is now the default,
  so the image is sharp instead of stretched.
- Automatic render resolution follows your GPU's cores, in the launcher and in the game: a base M4
  now draws at 1920x1080 instead of 1280x720.
- Interface text stays sharp at 2560x1440 and 3840x2160.
- The new Sera Collection HUD replaces the in-game HUD: weapon block, a reticle for every weapon,
  action prompts, the down state, markers and names over the world, objectives, notices,
  scoreboards, Horde's and Beast's boards and cards, the end of round and progression cards,
  Arcade's multiplier and the spectating bar. Each element can be switched between Modern and
  Original in Options, HUD.
- In Capture the Leader and Wingman, teammates' names show on the Sera Collection's paper tabs.
- Marking an enemy (L3 while aiming, or Ctrl or Q) shows a Sera Collection diamond over it with
  the name of who marked it.
- The Mortar, set down, shows where its shells will fall: a trail over their flight, bounces
  included, and a ring on the ground where the bomblets land. Its reticle is a charge and range
  gauge beside the centre, with the range in red when the shot would hit a roof.
- The Video menu is organised in tabs, and the controls and Local co-op menus follow the Sera
  Collection's look, with a side panel that explains each setting.
- The Gnasher and the Boltok reload one round at a time, as in Gears of War: E-Day: pull the
  trigger to stop the reload and fire with the rounds already in. A good or perfect active reload
  still fills the whole magazine, and the Gnasher holds 6 shells instead of 8.
- DualSense controllers light up and react: light bar, adaptive triggers and haptics. Xbox
  controllers' impulse triggers rumble too. Both can be set in the controls menu.
- Co-op: continuing the campaign from a checkpoint now brings every member into the game as their
  character, instead of leaving them waiting to join.
- Hammer Time unlocks from the awards you have already earned as well.
- Fewer crashes when a level loads or the map changes.

## 0.6.15

- Fenix Rising's and Forces of Nature's achievements that are earned in Horde and Beast can now be
  earned: every Horde wave on one of a pack's maps, Beast on all of a pack's maps, 20 Horde waves
  in a row without going down on a Forces of Nature map, the Cleaver as a hidden weapon, every
  fortification at its top level, every combat ribbon, and what you spend as the Baird worker.
  Waves you complete count across matches.
- When the downloadable content cannot be prepared for the game, Play says why instead of starting
  a game that cannot load it, and Installation shows the reason next to RAAM's Shadow. With map
  packs alone the game still starts.
- Online Horde and Beast from the lobby no longer list a bot nobody added on the scoreboard.
- On Windows with Visual Studio 2026, the launcher finds a compiler its C++ library accepts (the
  newest clang installed, Visual Studio's own included), and says which version is too old when
  none is.

## 0.6.14

- The launcher looks for updates before it opens, as Steam and Discord do: a small window says it
  is checking, and a new version downloads and installs there at once, with what's new and each
  step of the update. Then the launcher opens, already updated.
- An update found while the launcher is already open asks first, with what's new. With Later you
  keep playing alone and in local co-op; online needs the update, which installs the next time the
  launcher starts. It never interrupts the game: it asks when you close it.
- The update button and its messages fit the sidebar in every language, even in the smallest
  window.
- The achievements of the Horde Command Pack, Fenix Rising and Forces of Nature show in the
  launcher and in the game when those packs are installed, as RAAM's Shadow's already did. They
  cannot be earned yet: that comes in a later version.
- The multiplayer characters of Fenix Rising and Forces of Nature, such as Recruit Clayton Carmine,
  play as themselves instead of as Marcus, with or without RAAM's Shadow installed.
- With Steam Input on Linux, controllers Steam handles work in the game: the game uses Steam's own
  controller when Steam hides the real one. If the system does not let the game read a controller,
  the game now says so and how to fix it.

## 0.6.13

- The game tells Alboria its own version when it signs in, the same as the launcher's. It used to
  say 0.6.8 whatever its version, so when Alboria asked for a newer version to play online, the
  game asked you to update even with the latest launcher.
- A player who leaves your party online no longer stays "connecting" in it: they disappear at
  once when they leave, and about 12 seconds after their game or connection stops, when Alboria
  stops hearing from them.
- Playing online needs the latest version of Azura. When a new one comes out, the launcher
  updates itself and then the game; until then, an older version can still play alone and in
  local co-op, but not online. Everyone online then has the same version.

## 0.6.12

- The campaign keeps the difficulty you choose. Going back to the main menu and choosing
  Continue could turn it into Hardcore, because the save made at the start of each chapter
  recorded Hardcore whatever you had chosen. Saves made before this version keep the difficulty
  they recorded: start that chapter again to fix one.
- Continue picks your newest save of the campaign you choose, RAAM's Shadow or the main
  campaign, instead of the newest of either.
- A modern look for the active reload, as in Gears of War: E-Day: the perfect zone of the
  reload bar is gold, and after a perfect reload its bonus rounds show in gold in your magazine,
  with a glint of sunlight running over them, until you fire them or the bonus ends. Options,
  Game, Active reload: Modern (the default) or Classic, the game's own look. It only changes
  what you see; the bonus itself is the game's.
- A new mutator for Arcade and Horde, Perfect Ammo (Easy, -15 % experience): the bonus of a
  perfect active reload lasts until you spend those rounds, instead of running out over time.
  Switching weapons still ends it. The host chooses it like any other mutator; matchmade matches
  never use it.

## 0.6.11

- The diagnostic file holds much more of each game session: its whole log, also when the game
  split it into several files during a long session, from the last four sessions. Lines the game
  repeats hundreds of times are shortened, with a count of each, so they no longer push out the
  rest; errors are always kept whole. The file stays small enough to send by email.
- The diagnostic file says the computer's time zone, so the logs of two players of the same
  game (a co-op host and client in different countries) can be lined up.
- The launcher updates itself as soon as a new version is out: it installs it on its own when
  the game is closed (or right after you close it), and Play waits for it. Everyone plays on the
  same version.
- The downloadable content's multiplayer characters (Tai, Valera, RAAM, Elite Theron, Classic
  Carmine, Savage Creeper and Savage Marauder) are now yours when you choose them in Versus or
  Horde. Until now the game gave you Marcus or a Drone instead. Needs RAAM's Shadow installed.
- RAAM's Shadow plays more like it does with the game's last update: emergence holes seal and
  close as the levels expect, the satellite's camera survives a checkpoint, the squad no longer
  wastes fire on RAAM's Kryll shield, RAAM's Reaver reacts to hits as it should, the Brumak aims
  at the convoy, the add-on's weapon tips show, and the School's Berserker is as tough as
  intended. Continue picks up the add-on's newest save when you choose RAAM's Shadow, and the
  main campaign's when you choose the campaign.
- On a Mac the game's memory no longer keeps growing during long multiplayer sessions.

## 0.6.10

- A diagnostic file made after playing now holds that game session's logs. Until now the
  launcher's own quick checks of the graphics cards, made each time you press Play, could take
  their place, so a report about a problem in the game came without it.

## 0.6.9

- An edition of the game the launcher does not support yet is reported on Alboria's official
  Discord: Installation copies its details and Report on Discord opens the server.
- Alboria's buttons are embroidered in gold, as on its planet: the sun's rays on the main
  action, a vine on the others and thorns on the risky ones, and each carries the rune of what it
  does (a door to sign in, a key for codes, a bud to create). Its panels have a golden frame with
  a stitched seam and filigree in the corners.
- The launcher now comes from its own repository, and the part that builds the game is a separate
  kit; nothing changes in how you install, update or play.

## 0.6.8

- The game's log notes every audio dropout (a moment of silence because the game's audio came
  late), to find the cause of the short dropouts some players hear in cinematics on a Mac. If you
  hear one, Report a problem and say roughly when.

## 0.6.7

- Report a problem, in Installation, makes a .zip to attach to a report: the newest game logs, the
  settings and the system, cleaned of names, addresses and folders. You see the list before saving it.
- RAAM's Shadow: its achievements show their icons in the War Journal.

## 0.6.6

- Co-op campaign: "The host paused the game" goes away on the player who joins also when the host
  resumes while that player has no character yet (a checkpoint reload) or the chapter changes.
- Online play may send each player up to 100 KB a second, where the game allowed 10 KB, so busy
  scenes no longer hold back the other player's game.

## 0.6.5

- Co-op campaign: the player who joins gets their character before the chapter 6 zipline, also with a
  high ping, and can shoot on it; a weapon switch that got stuck on their side is cleared by itself.
- Co-op campaign: "The host paused the game" goes away as soon as the host resumes, also after the host
  reloads a checkpoint from its pause menu.
- Azura's own menus show every letter of their languages (Czech, Polish, Hungarian, Russian and the
  others), where some showed a question mark.
- PlayStation controllers: the L1 and R1 glyphs sit on the same line as the other buttons.

## 0.6.4

- The Video settings have a menu of their own, with the settings grouped and what each one does. What
  you choose is kept: a resolution or image scaling chosen by hand no longer goes back to what the
  upscaling preset picks, and the menu shows what the preset picks while it decides them. It also
  opens the brightness calibration and can put every Video setting back to its default.
- Alboria's notices show over the game's menus and ours, and their time left is a ring around
  Alboria's planet that no longer crosses the notice's frame.

## 0.6.3

- Public matches: you are sent to the closest host, measured without anyone seeing anyone's address,
  and never back into a match you just failed to join.
- Public matches: in the lobby, the teams are shared out again when someone joins or leaves, and the
  lobby's list shows each team right.
- Public matches go on much sooner when the host drops: the match moves to another player in about 9
  seconds instead of 16.
- Who hosts a public match no longer shows in the lobby's list or by which side they play.
- Alboria's notices and the countdowns to a restart or maintenance now show in the game too.
- The Versus, Horde and Beast online menus play their sounds.
- RAAM's Shadow: its chapters show in Select chapter when it is the only add-on you have.
- macOS: the game's memory no longer grows with each map or chapter you load.
- The launcher has Blog and Discord buttons in Account, and can approve a browser signing in to your
  account on alboria.org.

## 0.6.2

- RAAM's Shadow starts again when you play in an Alboria party: choosing it no longer starts the
  main campaign.
- The campaign menus no longer offer public campaign matches, which Azura doesn't have.

## 0.6.1

- Czech and Hungarian: play the game in them, with Azura's own menus and the Alboria overlay too.
- The Latin American Spanish edition of the game is supported.
- Joining a friend works again when the host has more multiplayer map packs than you.
- The lobby only offers the maps everyone in it has, in the host's map list and in the vote. Joining
  a match on a map you don't have now tells you so.
- Leaving a friend's party takes you out of their room too.
- Friends: choose to show yourself online, busy or invisible, from the launcher or the overlay. You
  are told when a friend comes online, and friends lists update at once.
- The overlay: your status under your name (Y, or E on the keyboard), X copies your room's code,
  and its pages change with LB/RB only.
- Leaving a public match from the pause menu no longer says the room closed.
- macOS: the game's memory no longer grows the longer you play.
- Corrected translations in the game's menus.
- The launcher's release notes open in a window of their own, which scrolls, instead of stretching
  the Play page.

## 0.6.0

- Public matches on Alboria. Versus, Horde and Beast have an online row in their menus: choose the
  playlists you like and Alboria finds other players and puts you in a match, your party always on
  one team. Players can join a match in progress, taking a bot's place, and when the host leaves
  the match goes on with another player as its host. Ranked matches aren't available yet.
- Friends can join you in a public match while your team has a place, from the game's friends
  list, the launcher or an invitation. If your team is full the invitation still arrives, and
  joining tells them there is no place left.
- When a party's leader joins another party, their whole party comes along, as long as everyone
  fits.
- Leaving a public match takes you out of your party: the others play on. A player who does nothing
  for two minutes in a public match is removed from it, the host included.
- Your Alboria friends in the game: the game's own friends list shows who is online and playing,
  and you can join them or invite them from there. Xbox Live parties are on Alboria by default.
- The Alboria overlay inside the game (Back + RB on a controller): friends, invitations and your
  account without leaving the game. Invitations and friend requests show as notices over the game,
  and Back + RT accepts an invitation.
- The launcher has a new look, Alboria's, and a friends list on the Play page: see who is playing
  and join their room in one click. It also shows Alboria's notices and whether the service is up.
- When Alboria is in maintenance, the game says so in its own language.
- Choose the saves folder from the Saves page; your saves are backed up first.
- The update button asks before updating, and waits while the game is running.
- The multiplayer map packs are recognised, listed and can be removed in Downloadable content.
- If your edition of the game isn't supported yet, the launcher shows its details with a button to
  copy them for your report.
- Smoother frame pacing: the game's frames follow your display's refreshes on macOS, Linux and
  Windows.
- Sounds in Azura's own menus in the game and in the Alboria overlay.
- Playing online needs this version: older versions can no longer connect to Alboria.

## 0.5.1

- Friends can join your room on Alboria as soon as the game starts. In 0.5.0 the room the game
  opened at start-up could not be joined: whoever used its code was sent back after a few seconds,
  until the party was switched to Local and back.
- The party panel in the main menu names your room's type, Joinable or Invite only, and follows it
  when you change it, also for the friends in your room.
- The game signs in to Alboria about once an hour instead of each time you open the party options
  or change the party's type, so changing it several times in a row no longer runs into Alboria's
  limit of sign-ins.
- macOS at 1920 × 1080: glass, water and smoke no longer look distorted from some angles, and
  textures no longer turn into a pixelated green one.
- Linux and Windows: the game's window shows the Azura icon in the taskbar, and on Windows
  azura.exe has it too.

## 0.5.0

- macOS: a new, faster way to draw the game, now the default. The launcher no longer replays the
  console's graphics commands step by step: it follows what the game means to do, skipping copies
  of the picture that were not needed and writing finished images straight from the graphics card.
  It works at every resolution scale. On Linux and Windows the console's way stays the default.
- The game's own effects can be switched off in the Video options: depth of field, dynamic
  shadows, ambient occlusion, bloom and lens flares. Turning off depth of field and dynamic shadows
  saves the most graphics card time (measured on macOS); the other three change the look only.
  Ambient occlusion stays off by default on Linux, as before.
- 1920 × 1080 in the render resolutions of the launcher and the game's Video menu. On macOS it sits
  between 1280 × 720 and 2560 × 1440 in detail and graphics card time; on Linux and Windows the game
  is drawn at 2560 × 1440 and scaled down to the screen, so it takes the graphics card time of
  2560 × 1440.
- macOS: cheaper pixel shaders in textures that need no sign handling, about 10% less graphics
  card time per frame in the scene measured. The first start after updating compiles the shaders
  again, with the usual "Compiling shaders" notice.
- RAAM's Shadow can be played. Downloadable content is a new panel in the launcher: it lists every
  Gears of War 3 pack with its state, and installs the packages you add into your saves folder. The
  launcher prepares what RAAM's Shadow needs from your own game files, and its achievements show in
  the achievements section.
- Downloadable content: it works when the game is a disc image (`.iso`) and packages can be added
  inside a `.zip`.
- Each installation now has a player identity of its own, so two players no longer share the same
  one. It is kept in the saves folder.
- The controller menu's texts follow the game's language.
- Alboria accounts, for playing over the internet with friends in this game and in the ones that
  come after it. The first time the launcher opens, also after updating, it asks how you want to
  play: create an account, sign in to yours or play with a local account (Local and System Link, no
  internet). Creating an account asks you to confirm you are 18 or older. An account has no
  password: a 6-digit code sent to your email signs you in. The new Account section shows your
  identity as Gamertag#tag, the gamertag (moved here from Installation), your devices, and lets you
  download or delete your data.
- Play with friends. System Link works on a local network: campaign co-op, Horde, Beast and
  private Versus, choosing System Link in the party options. Over the internet, with an Alboria
  account, a Joinable or Invite only party is a room on Alboria: friends join it with its code
  (Manage/Invite, Join by code). Players connect directly when their routers allow it, and through
  Alboria's relay when they don't. Options has a new Connection section with your Gamertag#tag, the
  direct connection setting and the latency.
- While Alboria can't send emails yet, accounts are created without a code. Once codes are back
  you'll have 48 hours to verify your email from Account (or Play), or the account will be deleted.
- Upscaling preset in the Video menu: it picks the render resolution for your screen and turns on
  image scaling (AMD FSR 1; MetalFX on macOS).
- Mouse: native mouse look with no aim assist, and the sideways turn while roadie running is
  capped.
- Linux and Windows: faster Vulkan, and 3840 × 2160 no longer shows a black picture.
- The launcher no longer stutters while it's in front: its animated background now costs a
  fraction of what it did.

## 0.4.5

- Linux and Windows: higher and steadier frame rates, most of all in combat, with light glows
  still hidden behind walls. The game gets what the graphics card has counted as visible sooner,
  copying the game's memory no longer splits up the graphics card's work, and less time is spent
  waiting for both to be ready.
- Linux and Windows: lights no longer flicker in busy scenes: when a frame tested more objects for
  visibility than there was room to count, the rest were taken as visible.
- Linux: far fewer stutters. Watching the game's memory no longer reads a large system file on every
  write (on Linux 6.11 and newer; older kernels work as before).

## 0.4.4

- Linux and Windows: light glows no longer show through walls. The stall reduction of 0.4.3 is
  removed, with its Stutter reduction row in the Video options: it made the game treat hidden
  lights as visible. A fix for those stalls that keeps the lights right will come later.

## 0.4.3

- Installing the game runtime shows why it failed next to the Install button, instead of looking
  as if nothing happened, and Install waits until a compiler is installed.
- Linux and Windows: smoother play. The game no longer waits for the graphics card to count what
  is visible before going on, which caused frequent short stalls.
- Vulkan (Linux and Windows): at 2560 × 1440 and 3840 × 2160, dark areas and shadows no longer turn green.

## 0.4.2

- Steam Deck and SteamOS: the launcher now finds the compiler once it is installed. The command it
  showed put the compiler inside a container, where the launcher cannot use it; it now installs
  clang on SteamOS itself, and the launcher says where to run it, that the deck user needs a
  password, and that a SteamOS update removes the compiler, so the command is run again after one.
- Bazzite and other image-based systems no longer suggest a container either.
- Video options: Field of view, from 80 (the game's) to 100 degrees. Aiming, cover and roadie run
  widen or narrow with it, and the camera turns as fast as with the game's field of view, with the
  mouse and the controller.
- Video options: Film grain can be turned off.
- With the mouse, aiming turns the camera as far as looking around does. Zooming in still turns it
  slower, and the keyboard and mouse settings' aim and zoom sensitivities still apply.

## 0.4.1

- A custom controller layout changes what the buttons do in play only: the menus keep the
  controller's own buttons (A accepts, B goes back), and their prompts show them.
- The PlayStation controllers in the controls menu are drawn closer to the real ones: the
  touchpad's light inside its edges, Create and Options beside it, and the PS button.
- Keyboard and mouse button prompts are easier to read: letters and digits in a smooth font, no
  glow smudging the text around them, and the movement keys drawn as two keys, W above ASD, instead
  of four tiny ones.
- PlayStation prompts: grey symbols for a DualSense and coloured ones for a DualShock 4, and the
  Create (Share) button where the game shows Back.
- Prompts in the HUD no longer cut the game's own marks around a button, such as the dots of a
  "hold" prompt.
- The button prompts take far less processor time: they no longer search the game's memory every
  two seconds, but look at each texture as the game loads it.
- Windows: the game no longer closes now and then as the intro movie starts.
- Windows: the game is no longer held at 20 FPS. It now reaches its frame rate limit, without
  tearing.

## 0.4.0

- Play has a Prepare shaders card: it compiles the shaders the game stored in your earlier
  sessions before you play, so they are ready instead of being made while you play. It shows its
  progress, remembers when it last ran, and offers to prepare again once the game has stored new
  shaders since.
- The launcher leaves the game the processor: its animations pause while the game runs or the
  launcher is in the background, it minimizes itself while you play and comes back when the game
  ends (Graphics, Launcher while playing), and it draws the game log only when it can be seen.
- The mouse turns the camera directly, as in a PC game: no dead zone for slow aiming, no limit on
  fast turns, and the camera stops as soon as the mouse does. Mouse sensitivity now sets the turn
  per pixel; if you raised it before, lower it again.
- Controls: in the game's Options, Controller and Keyboard and mouse open menus of their own.
  Controller offers the game's schemes (Default, Alternate) and a Custom one where any button can
  take another's action, shows what each does around a drawing of your controller, and has the
  game's controller settings (inverted axes, sensitivities, vibration and the rest). Keyboard and
  mouse gives every action two keys or mouse buttons (side buttons and the wheel included), and
  has the mouse settings: sensitivity for looking, aiming and zooming, inverted Y, acceleration,
  and pressing instead of holding to aim, zoom and roadie run.
- New keyboard and mouse defaults closer to Gears of War on PC, with no key doing two things.
  Keys you changed before are kept; Defaults in the Keyboard and mouse menu brings the new ones.
- In the menus Enter accepts and Esc goes back, as on a PC; in play Esc pauses, and on the title
  screen Enter starts. The main menu has an Options entry instead of Start's button.
- The button prompts in Azura's menus follow the device in your hands, keyboard and mouse or
  controller, and change as soon as you use another.
- Video options have a Performance overlay in the corner you choose: FPS shows the game's frame
  rate and the time per frame, Detailed adds the game's CPU and GPU use, and Advanced adds its
  memory use, a graph of the last seconds of frame times, the average frame rate and the 1% low.
- On Linux, the game and the programs the launcher starts use your system's libraries instead of
  the launcher's own copies (it fixes keyboard errors in the game log on newer systems).
- Windows (10 and 11, x86-64): the launcher comes as an installer, builds the game from your copy
  and keeps itself and the game up to date, as on macOS and Linux. To build the game it installs
  LLVM and Visual Studio's Build Tools with winget when they are missing.

## 0.3.0

- Local co-op: two players can play the campaign in split screen on one computer. In the game's
  Options, Local co-op gives a controller, or the keyboard and mouse, to player 2, who plays with
  a profile of their own (your gamertag with "(1)") and saves of their own.
- When a player's only controller switches off, the game pauses for them and a notice asks to
  reconnect it, or to press the confirm button on another controller to use that one. The same
  controller coming back plays for the same player again.
- On the title screen after player 2 joins, only player 1 can start, so the game always loads
  player 1's profile and saves.
- In the Options, Keyboard and mouse is followed by Local co-op, and the mature content settings
  (violence, mature language) are now at the end of Game.
- Image scaling offers what your graphics support: on Linux, AMD CAS and AMD FSR 1 as well.
- On Linux, far fewer hitches while the game prepares new graphics in the background.

## 0.2.2

- On macOS, Play shows the chip as one entry again, without an empty CPU entry.

## 0.2.1

- Fewer hitches the first time a new area or cutscene appears: the game prepares new shaders in
  the background, and shadows wait less for theirs.
- After this update, the game prepares its shaders again at its first start (the "Compiling
  shaders" notice); it takes a few minutes, only once.
- Play names the graphics as they are: Metal on macOS, and on Linux the processor and the graphics
  card as separate entries.

## 0.2.0

- Builds the game for this computer from your own copy of Gears of War 3, a folder or a disc
  image (.iso), with every fix of the project, and installs the compiler it needs when it is
  missing.
- Updates itself and the game when a new version is published: most game fixes install in seconds.
- Can be used with a controller (Xbox, PlayStation, Nintendo and others), with the buttons of the
  controller in hand on screen and an on-screen keyboard to type.
- In the game, the controller in your hands is player 1, whatever order your controllers were
  connected in.
- Display mode, render resolution, game language and gamertag, saves you can move and back up, and
  the achievements with their artwork.
