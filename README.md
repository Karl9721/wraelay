# Wraelay

A free overlay for Path of Exile 2 on Linux, made for the [niri](https://github.com/niri-wm/niri)
compositor. It also works on GNOME, on X11 and on other Wayland compositors. Press one key and it opens
above the fullscreen game, like the Steam overlay. Press the key or Escape and you are back in the game.

![The overlay with the build, exchange and notes windows open](docs/overlay.png)

What is in it:

| Tool | What it does |
| --- | --- |
| Search | Finds any item, gem, modifier, passive or keyword on [poe2db](https://poe2db.tw/us/) and shows the page inside the overlay, with the price |
| Build | Imports a build from Mobalytics, Maxroll, Path of Building and other websites, plans the passive tree, shows gear, gems and stats, and opens the full Path of Building |
| Item check | Reads an item that you copied in the game and finds what similar ones cost on the official trade site |
| Exchange | Prices of currency and unique items from [poe.ninja](https://poe.ninja/poe2), and a calculator |
| Campaign | Shows which boss or area comes next in the story, and a checklist of all permanent bonuses. It follows your character through the areas |
| Maps | Counts the maps of this session, with the time, deaths and levels |
| Trade | Shows what buyers write to you and where the item lies, and copies the answer |
| Regex | Makes search strings for waystones, tablets and gear that you paste into the stash search |
| Notes | Notes and timers. Like every window, it can stay visible above the game |
| Web | Any website above the game, in a browser of your own with its own profile |
| Settings | Size, darkness, league, browser, and a check of this computer |

It is one file that runs on every x86_64 Linux, needs no root rights and uses no processor time while
it is closed. It is free software (GPL 3) and has no ads, no account and no telemetry. It keeps
itself [up to date](#update).

Contents: [Requirements](#requirements), [Installation](#installation),
[Setting it up with an AI assistant](#setting-it-up-with-an-ai-assistant), [Use](#use),
[Settings](#settings), [Command line](#command-line), [Files](#files), [Update](#update),
[Removal](#removal), [Troubleshooting](#troubleshooting), [Report a problem](#report-a-problem),
[Is it allowed?](#is-it-allowed), [Limits](#limits), [Building it yourself](#building-it-yourself),
[How it works](#how-it-works), [Licences and thanks](#licences-and-thanks)

## Requirements

| What | Needed for | On Gentoo |
| --- | --- | --- |
| An x86_64 processor. AVX is not needed | everything | |
| A desktop: niri 25.02 or newer, GNOME, another Wayland compositor with `wlr-layer-shell` (sway, Hyprland, river, labwc), or any X11 session | the overlay | `gui-wm/niri` from GURU |
| `xwayland-satellite` | Steam and the game on niri, not the overlay | `gui-apps/xwayland-satellite` from GURU |
| glibc 2.31, `libwayland-client`, `libxkbcommon`, a Vulkan loader and driver | only the built-in Path of Building | `dev-libs/wayland x11-libs/libxkbcommon media-libs/vulkan-loader`, and `media-libs/mesa` with `USE=vulkan` |
| A browser: Firefox, LibreWolf, Zen, Waterfox, Chrome, Chromium, Brave, Vivaldi, Edge or a relative | only websites inside the overlay | for example `www-client/firefox-bin` |

The overlay itself is linked statically and brings its fonts along. It needs nothing from the table
except a processor and a desktop. If something for Path of Building or for websites is missing,
only that part is affected: Path of Building opens as a website, and websites open in your normal
browser.

How much it costs, measured on a laptop with four threads and 8 GB of memory:

| State | Memory | Processor |
| --- | --- | --- |
| Closed | 30 to 50 MB | nothing |
| A window pinned above the game | 35 to 75 MB | nothing, unless a timer runs |
| Open | 60 to 100 MB | only while something moves |

A website or Path of Building inside the overlay needs as much as it would need outside. Ten seconds
after you close the overlay they are paused and use no processor time. Close their windows if memory
is short.

## Installation

1. Download `wraelay-1.5.0-linux-x86_64.tar.xz` from the [newest release](https://github.com/Karl9721/wraelay/releases/latest) and unpack
   it, anywhere:

   ```sh
   tar -xf wraelay-1.5.0-linux-x86_64.tar.xz
   cd wraelay-1.5.0-linux-x86_64
   ```

2. Run the installer inside your desktop session, as your normal user and without `sudo`:

   ```sh
   ./wraelay install
   ```

   It takes the first of these keys that your configuration does not use yet: `Mod+G`,
   `Mod+Shift+G`, `Mod+F1`, `Mod+Alt+G`, `Mod+Shift+F1`, and tells you which one. `Mod` is usually
   the Super (Windows) key. You can choose the key yourself:

   ```sh
   ./wraelay install --key Mod+X
   ```

3. Check the computer:

   ```sh
   ~/.local/bin/wraelay doctor
   ```

   Every line with `WARN` or `FAIL` is followed by what to do about it. Warnings do not stop the
   overlay.

4. Press the key. Nothing needs a restart. The unpacked folder is not needed any more.

On niri and GNOME the installer binds the key. On other desktops it says what to add where, see
[On other desktops](#on-other-desktops).

What the installer does, and nothing else:

* copies `wraelay` to `~/.local/bin/` and Path of Building to `~/.local/share/wraelay/`,
* adds a menu entry and an icon below `~/.local/share/`,
* writes `~/.config/niri/wraelay.kdl` with the key and adds one `include` line to
  `~/.config/niri/config.kdl`. Before niri 25.11, which has no `include`, it adds marked lines to the
  `binds` section instead. The old file is kept as `config.kdl.before-wraelay`. The result is checked
  with `niri validate`, and if niri does not accept it, the old file is put back,
* or, on GNOME, adds one entry to the custom shortcuts of the keyboard settings.

The overlay starts by itself with the first press of the key. There is nothing to add to the
autostart, and no service.

### On other desktops

Everything except the key is installed in the same way. Bind a key to this command:
`~/.local/bin/wraelay toggle`. Examples:

```
# sway, in ~/.config/sway/config
bindsym $mod+g exec ~/.local/bin/wraelay toggle
# i3, in ~/.config/i3/config
bindsym $mod+g exec --no-startup-id ~/.local/bin/wraelay toggle
# Hyprland, in ~/.config/hypr/hyprland.conf
bind = SUPER, G, exec, ~/.local/bin/wraelay toggle
# Xfce, in a terminal, with your user name
xfconf-query -c xfce4-keyboard-shortcuts -p '/commands/custom/<Super>g' -n -t string -s '/home/YOU/.local/bin/wraelay toggle'
```

Other desktops have a page for keyboard shortcuts in their settings.

### What is different on GNOME and X11

* Websites and Path of Building open in windows of their own, and the overlay closes so that you see
  them. Only compositors with `wlr-layer-shell` can show them inside the overlay.
* On X11 without a compositor such as picom, the game stands still behind the open overlay, as a
  picture. It goes on running. Pinned windows are not see-through there.
* On GNOME the overlay closes when you switch to another window.
* With several monitors on GNOME, the overlay may open on the wrong one when the game runs as a Wayland
  program (`PROTON_ENABLE_WAYLAND=1`). Proton starts games as X11 programs by default, and then it opens
  above the game.

## Setting it up with an AI assistant

This part is written for an assistant that has a terminal on the computer of the player.

Rules:

* Nothing here needs root except installing missing packages. Ask the person before you install
  packages, and let them type their password themselves.
* Do not edit the niri configuration by hand. `wraelay install` does it, checks it and can undo it. The
  same goes for the shortcuts of GNOME.
* Do not change files of the game or of Steam, and do not add scripts that press keys in the game.
  That is against the rules of the game.
* Run the commands in a terminal inside the desktop session. Over SSH or in a text console the overlay
  cannot open.

Steps, each with its check:

1. Look at the computer.

   ```sh
   uname -m; echo "$XDG_RUNTIME_DIR|$XDG_CURRENT_DESKTOP|$WAYLAND_DISPLAY|$DISPLAY|$NIRI_SOCKET"; niri --version
   ```

   Expected: `x86_64`, a folder first, and `WAYLAND_DISPLAY` or `DISPLAY`. In a niri session
   `NIRI_SOCKET` is there too, and niri is 25.02 or newer. If the person uses niri and `NIRI_SOCKET` is
   empty, ask them to open a terminal in niri. If neither display is there, this is no desktop session.

2. Unpack the archive. If there is a `.sha256` file next to it, compare first:
   `sha256sum -c wraelay-*.tar.xz.sha256`.

3. Look before installing. This changes nothing:

   ```sh
   ./wraelay doctor --json
   ```

   It prints a list of objects with `name`, `state` (`pass`, `warn` or `fail`), `detail` and, if
   something is wrong, `fix`. `Session`, `Overlay surface` and `Files` must not be `fail`. `Key` is a
   warning at this point, because nothing is installed yet.

4. Install: `./wraelay install`, or with the key that the person wants: `./wraelay install --key Mod+X`.
   The exit code is 0 if everything worked. If the key is already taken, the program says by what, and
   changes no key. Ask for another key then. On a desktop other than niri and GNOME the exit code is 1
   and the output says how to bind the key: everything else is installed. Show the person the change,
   make it, and reload their window manager as it needs.

5. Verify.

   | Command | Expected |
   | --- | --- |
   | `~/.local/bin/wraelay version` | `wraelay 1.5.0`, or newer |
   | `niri validate`, only on niri | `config is valid` |
   | `~/.local/bin/wraelay doctor --json` | no `fail`, and `Key` and `Path of Building` are `pass`. On other desktops than niri and GNOME `Key` stays `warn` |
   | `~/.local/bin/wraelay show; sleep 1; ~/.local/bin/wraelay status` | `running (process …, … MB), open` |
   | `~/.local/bin/wraelay hide; sleep 1; ~/.local/bin/wraelay status` | the same with `closed` |

6. Handle the warnings that are left. `fix` says what to do. These are usual on Gentoo:

   | Warning | What to do, with root rights |
   | --- | --- |
   | `X11 programs`, only on niri | `emerge gui-apps/xwayland-satellite` (GURU). Without it neither Steam nor the game starts in niri |
   | `Graphics`: no Vulkan driver | set `VIDEO_CARDS` in `/etc/portage/make.conf`, `USE=vulkan` for `media-libs/mesa`, then `emerge --changed-use media-libs/mesa` |
   | `Path of Building`: libraries are missing | `emerge dev-libs/wayland x11-libs/libxkbcommon media-libs/vulkan-loader` |
   | `Browser` | `emerge www-client/firefox-bin`, or leave it: websites then open in the default browser |
   | `Memory` | only advice: add swap or zram |
   | `Game` | the game is not installed yet, or it is in a folder that Steam does not know. Set `game_dir` in the [settings](#settings) |

   GURU is enabled with `emerge app-eselect/eselect-repository`, `eselect repository enable guru`
   and `emaint sync -r guru`. Its packages are `~amd64`, so they need a line such as
   `gui-apps/xwayland-satellite ~amd64` in `/etc/portage/package.accept_keywords/`.

7. Tell the person which key opens the overlay (the last `ok` line of the installer, or
   `~/.local/bin/wraelay doctor`), and let them press it once. Only they can judge whether it opens
   above their running game.

If something fails, read [Troubleshooting](#troubleshooting), then `~/.local/state/wraelay/daemon.log`.

## Use

### Keys and mouse

| In the game | |
| --- | --- |
| the key from the installer | opens the overlay, and closes it again |
| Ctrl+C on an item, then the key | opens the overlay with the [item check](#item-check) |
| Ctrl+Alt+C on an item, then the key | the same, and the tiers of the modifiers are shown too |

| In the overlay | |
| --- | --- |
| Escape, or a click beside the windows | closes it |
| letters, when no field is active | go to the search field |
| Up, Down, Enter | choose a result. Ctrl+Enter or a middle click opens it in another window |
| drag the title of a window | moves it |
| drag its lower right corner | changes its size |
| the pin in its title | keeps it above the game when the overlay is closed |
| the row of signs at the bottom | opens and closes the tools |

Windows stay where you put them, also after a restart. Pinned windows let clicks and keys through to
the game; open the overlay to use or unpin them.

### Search

Type part of a name. Several words may come in any order, and small typing mistakes are forgiven. Items
that are traded show their price. On a page, links open in the same window, a middle click opens another
one, and pointing at a highlighted word explains it. "Find on this page" leaves only the parts that
contain your words, under their headings. The star keeps a page in the list that appears below the empty
search field. If no page has the name, Enter searches the web.

Pages are kept for a while, so they open at once the next time, and the most important part works
without the network: the list of names is built in.

### Build

Add a build with one of these:

* a code from Path of Building, copied with Ctrl+C before you open the overlay, or pasted into the
  field,
* a link, copied from the address bar: a build guide or planner of Maxroll, a build on Mobalytics, or a
  link from pobb.in, pob.codes, poe.ninja, poe2db, solvedexile, Pastebin or Rentry. Other pages work when
  they have a code or a link to one of these; type or paste those into the field,
* a build file for the Build Planner of the game (`.build`, also several in a `.zip`). A file that you
  just downloaded shows up as a button, and "Build files" lists those from your downloads and the game,
* "New passive tree", to start from nothing.

A guide with several stages, such as "Act 1", "Act 2" and "Endgame", keeps them: choose one above the
tree, the gear or the skills, and the other two follow.

Some websites, at times also Mobalytics, only let browsers read their pages. Then the overlay says so and
offers to open the page: press "Download Build File" there. For a character on poe.ninja, copy its code on the page.

The tree: drag to move, turn the wheel to zoom, click a passive to take it with the shortest way to
it, click a taken one to give it back with everything that hangs on it. Click an attribute passive with
the right button to change its attribute. The search field marks matching passives. The sum sign lists
what all taken passives add up to. "Both sets", "Set I" and "Set II" are the weapon sets.

When the game is installed, the tree also shows how far your character is. The game writes every passive
that you take into its log, and the overlay reads it there: passives that you have are teal, rings mark
those of the plan that you can take next, and "In the game: 7 of 115" counts them. Click that text when
you start another character, because the log does not say which character took a passive. Passives that
you took before the log began are not known. The overlay only shows this; it takes nothing for you.

"Copy code" gives a code that Path of Building and the sites above can read. "Path of Building" opens
the complete program with the calculation of damage and defence. The first time, Wraelay downloads its files,
about 400 MB. It shows how much is done, and it goes on while the overlay is closed. When the
connection breaks off, or the computer was restarted, it starts again by itself.

### Item check

Point at an item in the game, press Ctrl+C, then open the overlay. Choose which modifiers matter and
how high they must be at least, and press "Find prices". On a rare item everything usual is ticked already:
resistances as one sum, weapons by their damage per second, and an offer needs only most of the
modifiers. Point at an offer to see the whole item.

"Open on trade site" opens the same search on pathofexile.com. To buy, sign in there once; the browser
of the overlay remembers it.

Above the offers is the price in the middle of the cheapest sellers, because a single very low price is often
not meant seriously. Everybody counts once there, and equal offers of one seller are one line. Below are the
items that you checked before: click one to see it again with its prices, without a new search.

With Ctrl+Alt+C you also see how good the item is: the tier of each modifier, how high it rolled between the
lowest (0%) and the highest (100%) of that tier, and how many prefixes and suffixes are still free.

The trade site allows only a few searches per minute. If you ask too fast, the overlay says how long to
wait and does not ask before that.

**Waystones and tablets.** Click a modifier in the list above the search to mark it: once for deadly, again for
careful, again for good, and once more to remove the mark. The marks are kept for every other waystone and
tablet with the same modifier, so the next one says at once whether it is dangerous for your build.

### Exchange

Prices come from poe.ninja and are at most an hour old. Click a row to use it in the calculator, which
understands sums such as `12*35+4`. A double click opens the page of the item.

### Campaign

"Next" at the top says which boss or area comes next in the story of all six acts, where it is, and
what to do with what you find there. Where the game lets you choose the order, it shows all choices. Pin
the window to see only this and the bonuses that are still missing while you play.

The overlay reads the log file of the game for this. The log says which areas you enter, but not which
quests you have or when a boss dies. So a step is ticked when you get to an area that comes after it.
Until then, or when a guess is wrong, click the step to tick it or to take the tick away. This can
happen when you visit a friend who is further in the story, or change between two characters. A new
character is noticed at level 2.

Below that are the permanent bonuses: passive points, spirit, resistances and so on. The game writes most
of them into its log when you get them, and then they are ticked by themselves. Click the others, and
click again to take a tick away. The bonus of the area that you are in is marked, and the window warns when an area is too low
or too high for full experience. The percentage is about right, not exact: the game does not publish how it counts.
"New character" clears both lists.

### Maps

Counts the maps since you began to play: how long each one took, how often you died in it, and the levels
that you gained. When the game crashes or you restart it within an hour, the count goes on. "Start again" clears it. Time in town and in your hideout does not count, and coming back to the same map goes on
with it. Pin the window to see the clock of the current map while you play.

### Trade

Lists the messages that other players send to you. When somebody uses the text of the trade site, it shows the
item, the price and the place in your stash. "Invite", "Trade", "Thanks", "Sold" and "Remove" copy the command or
the answer. Press Enter in the game, then Ctrl+V and Enter. The overlay never types anything into the game. Pin
the window to see new messages while you play. Offers with instant buyout are sold without a message, so they
do not appear here.

### Regex

Choose which modifiers you want or want to avoid, press "Copy", click the search field of the stash or
of a vendor in the game and press Ctrl+V. The game accepts at most 250 characters; the overlay counts
them and uses the shortest text that is unique. Strings can be saved under a name.

### Notes

Everything is saved when you close the overlay, and every ten seconds while it is open. A timer rings in
the overlay and shows a message above the game: type `10` for ten minutes or `1:30` for a minute and a
half. Pin the window to see notes and timers while you play.

### Web

Your list of links, and a field for any address. Pages open inside the overlay in your browser, but
with a profile of their own, so your normal tabs stay out of it. "Edit list" adds and removes links.

## Settings

Most settings are in the Settings window. They are kept in `~/.config/wraelay/config.json`. Leave out
what you do not want to change. After editing the file, run `wraelay quit`; the next key press starts
the overlay with the new values.

| Name | Standard | Meaning |
| --- | --- | --- |
| `league` | `""` | League for prices. Empty: the current challenge league |
| `ui_scale` | `0` | Size of text and controls, for example `1.2`. 0: follows the height of the screen |
| `dim` | `0.62` | How dark the game gets behind the overlay, 0 to 0.95 |
| `pin_opacity` | `0.88` | Opacity of pinned windows |
| `animations` | `true` | |
| `item_on_open` | `true` | Open the item check when a new item is in the clipboard |
| `game_dir` | `""` | Folder of the game, the one that contains `logs`. Empty: look in the Steam libraries |
| `browser` | `""` | Browser program. Empty: the first supported one that is installed |
| `pob` | `""` | Path of Building program. Empty: the one that came with Wraelay |
| `embed` | `true` | Show websites and Path of Building inside the overlay. `false`: as normal windows |
| `pause_programs` | `true` | Pause those programs while the overlay is closed |
| `auto_update` | `true` | Install new versions by itself, see [Update](#update) |
| `links` | | The list in the Web window: `[{"name": "poe2db", "url": "https://poe2db.tw/us/"}]` |

## Command line

```
wraelay toggle [TOOL]    open or close the overlay, or one tool in it
wraelay show [TOOL]      open the overlay
wraelay hide             close it
wraelay pins             hide the pinned windows, or show them again
wraelay search TEXT      open it with a search
wraelay page NAME        open a poe2db page, for example: wraelay page Chaos Orb
wraelay open URL         open a website in the overlay
wraelay pob              open Path of Building
wraelay status           say whether the overlay is running
wraelay quit             end it completely
wraelay install [--key Mod+G | --no-key]
wraelay uninstall [--purge]
wraelay update           install the newest version now
wraelay update --back    return to the version before the last update
wraelay doctor [--json]  check whether this computer has everything
wraelay version
```

Tools: `build`, `item`, `exchange`, `campaign`, `maps`, `trade`, `regex`, `notes`, `web`, `settings`.

So a tool can have its own key. On niri, add it to the `binds` section of your configuration:

```
Mod+N { spawn "/home/YOU/.local/bin/wraelay" "toggle" "notes"; }
```

The same way a key can hide the pinned windows while you play, for example `Mod+H { spawn "/home/YOU/.local/bin/wraelay" "pins"; }`.
They come back with the same key, or when you open the overlay.

## Files

| Where | What |
| --- | --- |
| `~/.local/bin/wraelay` | the program |
| `~/.local/share/wraelay/rusty-path-of-building` | Path of Building |
| `~/.local/share/wraelay/wraelay-previous` | the version before the last update |
| `~/.local/share/wraelay/browser-*` | the browser profile of the overlay |
| `~/.config/wraelay/config.json` | settings |
| `~/.local/state/wraelay/state.json` | notes, builds, timers, checklist, window positions |
| `~/.local/share/RustyPathOfBuilding2/` | the files of Path of Building, and the builds that you save in it |
| `~/.local/state/wraelay/*.log` | messages of the overlay (`daemon.log`), Path of Building and the browser |
| `~/.cache/wraelay/` | pages and pictures. Can be deleted at any time |
| `~/.config/niri/wraelay.kdl` | the key on niri |
| `$XDG_RUNTIME_DIR/wraelay-*.sock` | how a key press reaches the running overlay |

## Update

From version 1.0.2 on, Wraelay updates itself. While it runs, it asks GitHub every three hours whether
there is a new release. It downloads that in the background, compares its checksum, and tries whether it
runs on this computer. Only then it replaces the program. The new version starts when the overlay was
closed for ten minutes and no program or pinned page is open in it, or the next time you log in. The
first time you open it, it says what is new. Settings, notes, builds, window positions and the key stay.

* Now instead of later: Settings, "Update now", or `~/.local/bin/wraelay update`
* Back to the version before: `~/.local/bin/wraelay update --back`. This also switches automatic updates
  off
* Never by itself: switch off "Install new versions of Wraelay by itself" in Settings

The checksum comes from the same place as the program. It protects against damaged downloads, but
whoever controls the GitHub account of this project controls the updates. Switch them off if you would
rather look at every version first.

From 1.0.0 or 1.0.1, or if you want to do it by hand:

1. Download the newest `wraelay-VERSION-linux-x86_64` archive from the [newest release](https://github.com/Karl9721/wraelay/releases/latest).
2. Unpack it and open a terminal in the unpacked folder.
3. Run the installer again: `./wraelay install`
4. Press the key. The installer closed the old overlay, so this starts the new version.
5. Check it: `~/.local/bin/wraelay version`

## Removal

```sh
~/.local/bin/wraelay uninstall
```

This removes the programs, the menu entry and the key, and puts the niri configuration back as it was. A key
that you added to your own configuration is yours to remove.
Notes, builds and settings stay. `wraelay uninstall --purge` removes those too.

## Troubleshooting

Start with `~/.local/bin/wraelay doctor`. The same check is in the overlay under Settings, "Check this
computer".

| Problem | What to do |
| --- | --- |
| The key does nothing | Run `~/.local/bin/wraelay toggle` in a terminal and read what it says. If that opens the overlay, the key is the problem: on niri run `niri validate`, then `~/.local/bin/wraelay install --key Mod+F1` |
| `this compositor has no wlr-layer-shell and runs no X11 programs` | Turn on XWayland, or use a compositor with this protocol, such as niri, sway, Hyprland, river or labwc |
| `XDG_RUNTIME_DIR is not set` | The session was started without elogind or systemd-logind. On OpenRC: `emerge sys-auth/elogind`, `rc-update add elogind boot`, and log in again |
| The overlay opens behind the game | On Wayland with `wlr-layer-shell` this cannot happen, because the overlay layer is above fullscreen windows. In gamescope the game covers everything: run the game without gamescope |
| The game is darker or slower while a window is pinned | While anything is above the game, the compositor has to combine both pictures. Unpin the window, or lower `pin_opacity` for a lighter look |
| X11: the game flickers or stays on top | Set the game to "Windowed Fullscreen" instead of "Fullscreen" |
| The item check does not see the item | Press Ctrl+C while you point at the item, then the key. If `wl-paste` in a terminal does not show the item either, the clipboard does not get out of the game: on niri update xwayland-satellite |
| "The trade site allows the next search in 30 seconds" | Wait. The site limits searches per address, and a browser with trade tabs counts too |
| The tree does not show "In the game" | The log has no passive yet, or the folder of the game is not known. See the next line |
| The campaign window does not follow | Settings must show the folder of the game. The log appears after the first start of the game: `logs/Client.txt` |
| Path of Building does not open | `~/.local/state/wraelay/pob.log` has its messages. `vulkaninfo --summary` must list a graphics card. Old ones, like Intel before 2015, cannot run it; use its web version |
| A website does not open inside | `~/.local/state/wraelay/browser.log` has the messages of the browser. Choose another browser in Settings, "Programs" |
| It does not update itself | Settings shows why under "Install new versions". Only the installed program does it, not one that was started from the unpacked folder |
| A new version makes trouble | `~/.local/bin/wraelay update --back`, and please [report it](#report-a-problem) |
| Text is too small or too big | Settings, "General", "Size" |
| It behaves strangely after an update of the game | New items appear on poe2db by themselves. The passive tree and the modifier lists are built in: get a newer version, or see [Building it yourself](#building-it-yourself) |
| Start from zero | `wraelay quit`, then delete `~/.config/wraelay`, `~/.local/state/wraelay` and `~/.cache/wraelay` |

## Report a problem

Open an [issue](https://github.com/Karl9721/wraelay/issues) and write what you did, what you expected and what happened. Add the output of these three commands:

```sh
~/.local/bin/wraelay version
~/.local/bin/wraelay doctor
tail -n 50 ~/.local/state/wraelay/daemon.log
```

Issues are public. The output names folders, and with them your user name: replace it if you do not
want it to be seen. A screenshot helps when something looks wrong.

## Is it allowed?

Wraelay does not read the memory of the game, does not change its files, does not press keys or click
in it, and does nothing in the game for you. It reads two things that the game offers itself: the text
that the game puts into the clipboard when you press Ctrl+C, and the log file `logs/Client.txt`. Trade
tools that many players use work in the same way. Grinding Gear Games does not approve any tool
officially, and neither this one.

Wraelay talks only to the sites that it shows: poe2db.tw, poe.ninja and pathofexile.com, and to a build
site when you import a link from it. It also asks github.com for new versions. It sends what you search
for and nothing about you.

## Limits

* Linux on x86_64. No Windows, and no support for the keys of every desktop.
* Windows that a program opens as separate programs, such as the file chooser of the browser, appear
  behind the game. Close the overlay and look at the desktop, or set `embed` to `false`.
* The overlay is for one screen: it opens on the one that has the focus.
* Prices are what others ask or paid. Rare items are hard to compare; look at several offers.
* What was tested, always above stand-ins for the game that run fullscreen:
  * Gentoo with niri 26.04: installation, keys, all tools, websites inside the overlay, update and
    removal.
  * Gentoo with GNOME 50 on Wayland, in a session without a real screen: installation, keys, typing,
    clipboard, pinned windows, switching windows, two monitors, websites, update and removal.
  * Gentoo with i3 on X11, with and without picom: installation, keys, search, pinned windows, websites.
    And an X server without any window manager: also the clipboard and two monitors.
* What was not tested: the overlay above the game itself, the window of the built-in Path of Building,
  computers with other graphics drivers than the one it was made on, GNOME on X11, and other desktops,
  such as Xfce, Hyprland or sway. If something is wrong there, please [report it](#report-a-problem).

## Building it yourself

The complete source is in [this repository](https://github.com/Karl9721/wraelay) and in the folder `source` of the archive. Needed: `rustup` with a current stable
toolchain, [zig](https://ziglang.org/download/) and `cargo-zigbuild`. This version was made with Rust
1.100 and zig 0.17.

```sh
rustup target add x86_64-unknown-linux-musl
cargo install cargo-zigbuild
cd source        # in the archive; not needed in a copy of the repository
tools/build.sh
target/x86_64-unknown-linux-musl/release/wraelay version
```

Tests: `cargo test`. A normal `cargo build --release` works too and gives a program for your own
distribution.

After a big patch of the game, `data/update.sh 1_0` fetches the newest passive tree, modifiers, areas
and the index of poe2db into `assets/`. The number is the newest folder in
[TreeData](https://github.com/PathOfBuildingCommunity/PathOfBuilding-PoE2/tree/dev/src/TreeData).

`tools/build-pob.sh` builds the Path of Building program, and `tools/package.sh` makes the archive and
the three files that the automatic update needs: `update.json`, `wraelay.gz` and
`rusty-path-of-building.gz`. All of them belong to the release.

## How it works

The first command that shows something starts a background process, which waits on a Unix socket. Later
commands only send one line to it, so the overlay is there at once. The process is a Wayland client with
one `wlr-layer-shell` surface on the `overlay` layer, which compositors draw above fullscreen windows.
While the overlay is open the surface takes the keyboard; when it closes, the surface is destroyed and
the game gets the keyboard back. With pinned windows a small surface without input stays.

On X11 it is a window that the window manager does not touch, like a menu, with an alpha channel if a
compositor is running. GNOME on Wayland has no layer shell, so the overlay is an X11 window there too,
but one that GNOME manages, because GNOME gives the keyboard to no other.

The interface is made with [egui](https://github.com/emilk/egui) and drawn by the processor into shared
memory, only where something changed. That is why it needs no graphics driver and does not disturb the
game.

A website or Path of Building is a normal program. The overlay gives it a Wayland socket of its own and
passes everything on to the compositor, but turns its window into another surface of the overlay layer
([wl-proxy](https://docs.rs/wl-proxy)). Its picture goes directly to the compositor, without a copy.

| File in `src` | |
| --- | --- |
| `main.rs`, `daemon.rs`, `ipc.rs` | command line, background process, socket |
| `screen.rs`, `wl.rs`, `x11.rs`, `raster.rs` | what both displays have in common, Wayland, X11; drawing |
| `app.rs`, `theme.rs`, `hub.rs` | windows, search field, dock; look; what the tools share |
| `poe2db.rs`, `page.rs`, `reader.rs` | index, pages and how they are shown |
| `build.rs`, `pob.rs`, `tree.rs`, `treeview.rs` | builds, codes, passive tree |
| `share.rs`, `sheet.rs`, `names.rs` | builds from websites and files |
| `pobfiles.rs` | downloads the files of Path of Building |
| `item.rs`, `check.rs`, `trade.rs` | item text, item check, trade site |
| `prices.rs`, `market.rs`, `campaign.rs`, `route.rs`, `game.rs`, `runs.rs`, `regex.rs`, `notes.rs`, `web.rs` | the other tools |
| `embed.rs`, `guest.rs` | programs inside the overlay |
| `config.rs`, `settings.rs`, `doctor.rs`, `install.rs`, `update.rs`, `niri.rs`, `gnome.rs`, `net.rs`, `sys.rs` | settings, checks, installer, updates, network |

## Licences and thanks

Wraelay is free software under the GNU General Public License, version 3 or later (`LICENSE`).
The part that embeds programs is derived from the `wl-paper` example of wl-proxy by Julian Orth.

Path of Building is [rusty-path-of-building](https://github.com/meehl/rusty-path-of-building) (MIT),
which runs [Path of Building for PoE 2](https://github.com/PathOfBuildingCommunity/PathOfBuilding-PoE2)
(MIT). The fonts are Fira Sans Condensed and Grenze (SIL Open Font License). The texts of all licences
are in the folder `licences`.

The data comes from [poe2db](https://poe2db.tw/us/), [poe.ninja](https://poe.ninja/poe2), the trade
site of the game, Path of Building and [RePoE](https://repoe-fork.github.io/poe2/). Thank you.

This is a fan project. It is not affiliated with or endorsed by Grinding Gear Games. Path of Exile is
a trademark of Grinding Gear Games.
