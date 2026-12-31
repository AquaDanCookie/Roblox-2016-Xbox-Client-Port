# Changelog

## [0.6.0] (2026-12-31)

### Added

- Unfriend, Block and Report. Open them with the three dots on someone's
  profile, or by choosing a person in the Friends tab. Unfriend and Block ask
  before doing anything.
- Report lists the reasons from Roblox's own report form and takes an optional
  comment. If a report cannot be sent, the panel links to the form on
  roblox.com.
- A blocked person's profile shows Unblock instead of Chat, Add Friend and Join.

## [0.5.0] (2026-12-30)

### Added

- Profiles show the person's bio, join date and total visits. Scroll down for
  their friends, their communities and role in each, the experiences they made,
  their favorites and their latest badges. Friends, communities and experiences
  open inside the shell. The bio, friends and badges need a signed-in account.
  Anything the person keeps private is marked Hidden.
- Back returns through the profiles and experiences you came from, at the same
  scroll position.

### Changed

- Recently Played is sorted by when you last played each game and shows how long
  ago that was. Games you opened in Sober or the Roblox app count too. Roblox
  does not share play times, so a game played on another device shows a limit,
  such as "Played over 12 days ago", or no time if nothing is known.
- Profiles of people who are already your friends no longer show Add Friend.

### Fixed

- Favorites showed "0 playing" on games that had players. It now shows the live
  count, refreshed every minute.
- Experiences without a description did not open.
- A deleted account among someone's friends made the whole friend list fail to
  load.

## [0.4.0] (2026-12-28)

### Added

- Windows build. Unpack the zip and run `roblox-2016-xbox.exe`. The exe is not
  signed, so SmartScreen may warn the first time.
- On Windows, Play opens the game in the official Roblox app, including a
  chosen public, friend's or private server. The shell shows Joined only after
  Roblox's own log confirms it, and says so when Roblox joined with a different
  account than the one signed in to the shell.
- On Windows, the shell comes back when you leave the game or close Roblox.
- On Windows, Sign In uses Edge, Chrome, Brave, Vivaldi, Firefox or a browser
  based on it, with a temporary profile that is deleted afterwards. The session
  is kept in Windows Credential Manager.
- `CHANGELOG.md`, with the notes of the earlier releases.

### Changed

- The Linux download is now named
  `Roblox-2016-Xbox-Client-Port-v0.4.0-x86_64-linux.tar.gz` and unpacks to a
  folder of the same name. `install.sh` works as before.

### Not on Windows

- The Sober options: session import, the in-game cursor, font and replacement
  files, console menus and the larger interface. Settings has a Cursor tab for
  the arrow in this menu instead.

## [0.3.1] (2026-12-28)

### Added

- The title screen says when a browser, Sober or ffmpeg is not installed.
  Settings > Diagnostics lists the install command for your distribution, and
  `roblox-2016-xbox --check` prints the same list.
- A dialog names the package to install when the window cannot open because a
  system library is missing. `install.sh` checks for missing libraries too.

### Changed

- Sign In opens the Roblox login page in a browser you already have, in its own
  window with a temporary profile. It works with Firefox, Chromium, Chrome,
  Brave, Edge, Vivaldi, LibreWolf, Floorp, Waterfox and Zen, including Flatpak
  and Snap packages.
- The download runs on glibc 2.35 or newer. 0.3.0 needed glibc 2.43.

### Fixed

- The app closed right away without a message on systems without WebKitGTK. It
  no longer uses WebKitGTK or GTK.

## [0.3.0] (2026-12-18)

### Added

- A game's page scrolls below Play to its Store, an Information table and its
  Social Media links, all of which open inside the shell.
- SERVERS button next to Play and Favorite, with tabs for public servers, the
  servers your friends are in and the private servers your account can join.
  JOIN starts that exact server.
- LB and RB switch tabs in the Servers popup, LT and RT scroll it.

### Changed

- "Return to this shell when I leave a game" sets Sober's `close_on_leave` only
  for games started from the shell and puts Sober's own value back afterwards.

## [0.2.1] (2026-12-12)

### Changed

- The background video plays from a copy scaled to 1440p ahead of time, which
  cuts ffmpeg's CPU use by more than half.
- Video frames are read straight into the image buffer. Together the menu went
  from about 2.1 CPU cores to about 0.9 on the test machine (Ryzen 5 5600X,
  RTX 3060).

## [0.2.0] (2026-12-06)

### Added

- Recently Played screen, which merges the account's Continue row with games
  launched through the shell.
- Side panel for friends with Join, View Profile, Chat and Add Friend.
- Classic arrow cursor in black or white, in the shell too if you want.
- "Larger in-game interface" option, which turns off Sober's HiDPI mode.
- Default profile picture and descriptions for the settings rows.

### Changed

- Redrawn loading screen with a Cancel button that also works with Esc.
- Selection outlines, side margins and pop-up timing follow the 2016 captures.
- The menu theme plays its three sections in order with matched levels, and
  drops to 40% on a game's details page.
- The background video decodes at up to 1440p, on the GPU when available.
- Overlay and Sober settings are backed up and restored on reset.

### Fixed

- Outlines flickered along button edges and blinked between tabs.
- The friend Join button and its outline were clipped.
- Renamed copies of the release media in the user folders could hide updated
  files. The installer now removes them.

## [0.1.4] (2026-11-14)

### Added

- The 2016 background video, menu music and UI sounds ship with the release.
  `install.sh` copies them for the desktop launcher, and your own files still
  take priority.

## [0.1.3] (2026-11-10)

### Fixed

- Friends who are on the Roblox website show as Online instead of "Website".

## [0.1.2] (2026-11-06)

### Fixed

- Long button labels shrink to fit instead of running past the button.
- The text on the launch screen is centred, and "Return to shell" has a button
  wide enough for its label.

## [0.1.1] (2026-11-05)

### Added

- MIT and Apache 2.0 license files.

### Changed

- The button that stops waiting for a launch reads "Cancel".

### Fixed

- Buttons show their outline under the mouse on screens where hovering does not
  move the selection.

## [0.1.0] (2026-11-04)

First release for Linux.

### Added

- Title, sign-in, Home, Games, Search, Details, Favorites, Profile, Friends,
  Chat, Avatar and Settings screens in the style of the 2016 Xbox One app.
- Live catalog, search and account data from Roblox's public web APIs.
- Game launches through Sober, with Joined shown only after Sober's log
  confirms it.
- Keyboard, mouse and gamepad input.
