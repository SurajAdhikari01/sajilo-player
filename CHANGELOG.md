# Changelog

All notable changes to this project are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [0.8.3] - 2026-12-30

### Added

- **Linked devices.** Link two devices once: type the six-digit PIN one shows on the other,
  or scan its code (Settings, General, Linked devices). Add-ons, settings, lists and your
  place in each video then stay the same on both while they are open on the same Wi-Fi;
  accounts and keys only if you say so. Everything between them is encrypted, with no
  account or server.
- The search box is in the middle of the top bar, on every page. Click it, or press /,
  and it widens into the search page; Escape empties it, then goes back. Long show and
  episode names beside it are cut short; point at one to read it whole. Home and "Series /"
  are gone from the bar, as the sidebar and the menu have them.
- Controls answer the pointer: buttons, posters, episodes and cards sink while pressed,
  hearts and ticks pop, the sidebar's highlight slides to the page you open, pages rise
  into place, and notices slide out as they came. The player's icons move too: the gear
  turns as its menu opens, and Next hops forward. Settings, Reduce motion turns it off.
- Pick the season from a menu in the list of episodes beside the video, or with the
  arrows on either side of it, all in one line with how many are watched. The line that
  filled up under it is gone; the count says it.
- The player's menus are sorted. Audio & subtitles has a tab for each: pick a subtitle,
  add one, adjust it, with the rarely used options under More; loudness and audio sync
  sit with the audio tracks. Settings is in three groups: Playback, This video, Window.
  A track with no language says so, in place of "Track 1".
- Playback speed is easier to set: large figures, a slider with − and + for fine steps,
  and 1.0, 1.25, 1.5, 2.0 and 3.0 one press away. It now goes up to 3×.
- **The browser and phone player has everything within reach.** Subtitles are listed by
  language: those in the video, files that came with it, and a search online. Set their
  timing, size and backing; pick the sound track, speed and quality; skip the intro; open
  the list of episodes or go to the next one. A computer's browser has volume and keys.
- Mark episodes and films watched, or not, on a phone or in a browser, and keep My list
  there: it is the same list as the profile's Watchlist on the computer.
- Watching in a browser at home no longer needs the internet: the piece that plays the
  streams comes from Sajilo itself.
- F11 for full screen: the video while one plays, else the window.
- Every quality in the list of streams has a line under it, "12 streams", that opens the
  streams themselves. It stays closed until you press it.
- A menu button at the top left beside the video slides the sidebar in, with the rest
  darkened. Press the same button again, beside the menu, or Escape, to go back to the
  video.

### Changed

- The bar at the bottom links to Sajilo on GitHub, in place of who made it.
- The player's menus are nearly solid in both looks, so they read well over any picture.

### Fixed

- Without a TMDB key, Home's rows from Cinemeta and the episodes of its series were missing
  after that service changed. Sajilo now follows an add-on that has moved, with the same
  safety checks on the new address, and reads episodes and streams that name something twice.
- Playing something else while a video is in the small player, or from a title's page, no
  longer shows the old video's picture for a few seconds, or an empty page. The loading
  screen comes at once and stays until the new video has a picture, and the old one stops.
- After backing out of a video that was still starting, the next one opened within two
  minutes was stopped at once, and its loading screen stayed up for good. It plays now.
- Picking a version of the video that is already starting no longer opens an empty page
  with the video in the small player.
- "Ready on this computer" is said only of a whole copy; one that is still downloading says
  how much of it is here.
- The line beside the sidebar no longer shows a resize cursor: it can't be moved.
- A video that plays from a link or from your own files gets the player's page as well.
- The loading screen's text is readable in the light look, and it fills the screen when a
  video is started in full screen. The list beside it keeps its watched ticks meanwhile.
- A film or series plays in the language it was made in. A dub that connected first
  could win, and an episode fetched ahead could be one; now a dub plays only when you
  choose it, or when there is nothing else.
- The "Who's watching?" page, the banner on the Stats page, the player's menus and the
  charts of a download follow the light look; they were dark, or white on white.
- A switch that is off can be seen on the light look; it was white on pale pink.
- Going on with a video on the phone starts where you are on the computer. The code it
  scans always said "from the start".
- The phone's pages no longer show the word "null", its controls come up with a tap and
  stay up, and its subtitles load every time, in step with the sound after any jump.
- Going full screen no longer flashes the sidebar behind the video, or goes dark on the
  way. On a Mac the window itself now grows with the video playing in it, instead of
  macOS fading from one picture to another.
- An episode that isn't out yet says so, with the day it comes out, in every list and
  under the video. It is no longer fetched ahead, and playing one warns that the copy
  may be a leak or a fake. Days now come from streaming, not only from television.
- An episode no longer ends in the middle and jumps to the next one when the drive
  stops answering for a moment. Reads and writes are tried again for a few seconds, and
  an episode only counts as finished near its end.
- An episode already on the computer plays from there at once. A series that comes as
  one torrent for each episode had it look for a stream first ("connecting to peers").
  One press on it in the list beside the video plays it, whichever torrent it is in.
- The list of episodes beside the video shows what is watched and downloaded in every
  torrent of the series, not only the one playing, and Next goes on in the others.
- When a video ends, the page of its title opens with all its episodes, not a page of
  that one download.
- Linux and Windows: full screen fills the screen from a maximized window too. The
  title bar stayed on top.
- Linux: the app has its icon in menus, the dock and the task switcher.
- In a low window the links in the sidebar no longer run into the profile at the bottom:
  they sit closer, then scroll.

## [0.8.2] - 2026-12-26

### Added

- **Pick the language you watch in.** An Audio button beside Play lists every
  language found, the original first: those of the copy on your computer and
  those of the versions online. Picking one plays it in that language, and
  Sajilo keeps to it for that film or series. It takes the place of Sub and Dub,
  which only anime had, and works for every title.

- **Pick what to download for offline.** The offline button of a series, and Choose…
  beside Next 3, 5, 10, open a list of its episodes: tick a whole season or any of
  them, see what they take on the drive, and keep them once watched if you like.

### Changed

- Search results start near the top: the heading is one line, and titles called what
  you typed come before the films of people with that name.

### Fixed

- Videos start much sooner when downloads are kept on a USB drive in exFAT or FAT.
  Such a drive has to fill a file with zeros up to where something is written, and
  the first picture needs the file's end: that could take a minute. What arrives is
  now played from memory while the file is filled in the background.
- The bar at the bottom no longer goes on saying "Streaming" once a video has
  finished, closed by itself or been deleted while it played, and full screen is left
  when a video ends.
- A language or quality profile chosen on a title's page shows at once. The choice
  was kept, but its button never changed.
- A chosen language is no longer overruled by a track picked in the player before,
  and a version without it no longer plays while another has it.
- Home no longer fills with a row of raw file names while a season is added: each
  title is one small card with its poster, how many episodes are in, and a button
  to stop.
- Removing a title also stops the episodes still being added for it. They stayed on
  Home as "Adding …", and one that finished later put the title back in the library.
- Up next on Home uses its whole width, so names and minutes left aren't cut off,
  and the button that removes a title is no longer the brightest one there.
- Messages in the corner ("Removed …", errors) are one plain card, with a sign that
  fits what happened, no orange frame and no bar running along the edge.
- Tabs, menus and buttons in one row are the same height on every page: Library,
  Search, Live TV, Calendar, Following, Settings, Year in review and a series'
  seasons.
- A Live TV channel that was closed, or that took too long to start, no longer plays
  on as sound with nothing on screen. A channel with a single stream also gets longer
  to start before Sajilo says it isn't working.
- Starting a video while others download no longer holds the app up for seconds when
  the downloads are on a slow or external drive.
- Download "Season 1" and "Next 3, 5, 10" work when the season's torrent is already
  added. Episodes in it that were never fetched counted as downloaded, so the
  buttons were greyed out. Next now also passes over the episodes you have.
- A title you keep says "Kept", not "Offline", which read as if a whole season were
  downloaded; its card in Downloads says how many of the season's episodes are here.
- On Windows, times are in the computer's own time zone again: "Ends at" in the player,
  the Calendar, Following, the TV guide and the hours set for downloads were in UTC.
- "Eng Subs" in a version's name no longer counts as English audio.

## [0.8.1] - 2026-12-26

### Fixed

- On a Mac, a notification never opens Script Editor: a copy of Sajilo that isn't
  the app itself no longer sends one.
- On a Mac, Sajilo has its own icon in Finder, Launchpad, Spotlight and
  notifications, instead of the blank one, also while it isn't running.

## [0.8.0] - 2026-12-26

### Added

- <kbd>⌘K</kbd> (<kbd>Ctrl K</kbd>) opens one box that goes to any title, page,
  setting or profile, forgives typing slips and starts with what you watched
  last. <kbd>/</kbd> still puts the cursor in the sidebar's search.
- **Details without leaving the page.** Point at a poster and press the round
  button, or right-click it: what it is, the trailer, Play and your lists.
- **A TV guide.** What is on now and next on each channel, and a grid of the day.
  It comes from the playlist, or from an XMLTV address you add in Settings.
- **Stats of what you watch**, a year in review included: hours, films, episodes, favourite titles and genres,
  the busiest day and the longest streak, to save as a picture. It is made on
  this computer from your own history.
- **What fits tonight?** in the Library: say how much time you have and get three
  titles that fit, each with why. A **Watch again** row on Home brings back what
  you finished a while ago.
- **Not interested** on any poster's right-click menu leaves a title out of
  suggestions, and "Because you watched" now follows what you finished, not what
  you gave up on.
- **Subtitles after jumping back**: with subtitles off, a short jump back can show
  them for ten seconds. Turn it on in the subtitles menu.
- **Sound delay per headphones.** Under Sound in the player, "Always on" keeps the
  delay for the headphones or speakers in use, on top of each video's own.
- A list of chapters in the player's settings, and <kbd>?</kbd> shows the keyboard
  shortcuts on every page.
- **Make a clip.** The last 10, 30 or 60 seconds as a video, or 6 as a GIF, with
  the subtitles you were reading.
- **Learn a language from subtitles.** Click a word for what it means, keep it,
  pause after each line, and take the words to Anki.
- **Big-screen mode** for a TV: full screen, larger, and moved with the arrow
  keys or a game controller. A controller works without it too.
- **Ambient light**: the black bars around a video glow softly with its colours.
- **Open in another player**: IINA, VLC, PotPlayer or mpv, from where you are.
- **Trailers and extras** of a title in one menu: teasers, scenes, making-of.
- `4K`, `HDR`, `Dolby Vision` and `Atmos` badges on what you have.
- **Show on Discord** what you're watching, only if you turn it on, and never
  from a private session or a Kids profile.
- **Sajilo in Nepali.** Choose the language in Settings, General. Settings and
  <kbd>⌘K</kbd> are searched in Nepali and English.
- First start: a free film (Big Buck Bunny or Sintel) in one click, before any
  set-up.
- **An opening.** "Sajilo" writes itself and slides into the S while Home loads
  underneath. A click or a key skips it, and reduced motion turns it off.
- **Wait and watch without stops.** When a video downloads slower than it
  plays, the player says how long to wait, plays by itself when it is ready,
  and offers a lighter version of the same video.
- **Leaves a version nobody has all of** shortly before the missing part, and
  says why it switched.
- **The TV's sound from here**: a volume bar and mute on the remote, with the
  Up, Down and M keys.
- **A better screen while casting**: the poster and artwork, the real name and
  episode instead of the file's, and plain words when the TV refuses something.
- **A remote while casting.** The TV's position, play, pause, jump, next
  episode, subtitles and stop take the place of the picture, and the keyboard
  and media keys drive the TV too.
- **Casting in the background.** Watch the same video or another one here, or
  close the player: the TV goes on, with its controls in the bar at the bottom.
  The next episode follows on the TV by itself.
- **Close the lid while casting** on a Mac or Linux laptop: the TV keeps
  playing. Ten minutes after it stops, the lid puts the computer to sleep again.
  Closing the window asks whether to keep the TV playing.
- The bar at the bottom shows the version and who made Sajilo, and opens its
  page on GitHub.
- **Every player key shows what it did**: volume, speed, subtitles and their
  timing.
- Hold the mouse on the video for double speed, hold an arrow key to skip in
  growing steps, and press U to undo a jump. "Play from the beginning" sits
  beside Continue on a title's page.
- **Search understands what you type**: "dune 2021", "90s comedy", "horror
  movies". Typing slips, accents and "spiderman" for "Spider-Man" are fine.
- **Filters** for type, genre, years, rating and "In my library" in search and
  on genre pages, and for type and genre in the Library. Matching Live TV
  channels show in search once the channel list has loaded.
- **Undo.** Removing a title, or marking a whole one watched, can be taken back
  for 20 seconds. Files are only deleted after that.

### Changed

- **Arrow keys work on every page**: they start on the page, the ring shows where
  you are, and rows and pages scroll along.
- A poster you click flies to its place on the title's page, and a poster still
  loading shows in its own main colour.
- **Nothing to do means doing nothing.** The window draws only when something
  changed, and only the part of the library that changed is worked out again.
- **Far less written to the disk while you watch.** Only your place is saved every
  few seconds, on one short line, instead of the whole library. A crash loses at
  most the last few seconds, and a private session still leaves nothing.
- The window opens while the player and your library load, and a title's page
  takes on a little of its poster's colour.
- A film uses about 230 MB less memory: the player reads 90 seconds ahead
  instead of always filling its 256 MB buffer.
- **A TV no longer stops to load when the drive is busy.** Sajilo read the video
  for it in small pieces, so each pause of a slow USB drive reached the TV; now
  up to 24 MB are kept ready.
- **A busy TV gets the video too.** One still busy with the last video refused the
  next, and Sajilo let go of it, leaving nothing to control it with; now it
  waits its turn and asks again.
- **The TV's controls stay in reach.** Leave the player and they sit in the bar
  at the bottom of every page; click the title there to open the full remote.
- **Samsung TVs can jump.** Sajilo didn't tell them that a video can be skipped
  through, so they refused, and a film you resumed began at the start.
- **A TV that starts slowly still gets to your place.** Many refuse to jump
  until they really play; Sajilo now asks again once they do.
- **Other downloads wait before a video freezes**, not only once it has: they
  pause while it downloads slower than it plays with little buffered.
- The loading screen says about how long is left, and a video that stops to
  buffer shows who is sharing it and how fast.
- **The player's buttons and keys never wait for the video.** Seeking, pausing
  and changing the volume used to hold up the whole window until the video
  player answered. Dragging along the seek bar goes straight to where you let go.
- **Few seeders:** a seeder that drops while you watch is tried again within 30
  seconds. It used to take up to an hour.
- **Less memory.** Every poster was kept in memory twice; now once. On a Mac
  short of memory, those copies went to disk and helped freeze the app.

### Fixed when moving around

- A long download folder is no longer drawn over the text beside it in Settings.
- Watch together: "Connected" no longer runs off the right edge of the window.
- The number of downloads at once says "All" when there is no limit, not
  "0 episodes".
- **A film you left while it was still loading never starts later.** With no
  peers, the app went on trying its other versions after you had gone, and one of
  them could start while you were looking for something else.
- **The loading screen goes as soon as the video plays.** With a busy or slow
  drive, sound could start several seconds before the picture was shown.
- Pages that found nothing or couldn't load say so in plain words and offer the
  next step, such as "Try again" or "Look again".
- A slow download drive no longer holds up the rest of the app.
- A download that has shared as much as you chose stays stopped; it started
  sharing again within seconds.
- **Switching subtitles or sound no longer stops the video.** It said
  "Buffering" for a moment each time, though the video was already loaded.
- **The episode you watch downloads first.** The next one waits until all of it is
  here, or until you near its end, so the two no longer share the connection.
- Downloads shows one card for each title, with its episodes by season, however
  many parts they came in. Deleting asks which part, or all of it.
- The window no longer waits for mpv while drawing a picture, which could hold it
  up when the computer was busy.
- What was made ready on a title's page is kept while you read it, instead of
  for 20 seconds.
- Home no longer shows the picture of an episode you haven't begun when spoilers
  are hidden.
- The last video's picture gives its memory back when you close it.
- Words on Home, Library and the tabs that stayed English in Nepali.
- The keyboard shortcuts are in Nepali too, and scroll in a small window.
- In a small window, Play is no longer cut off in a title's quick details, and
  <kbd>⌘K</kbd> no longer runs past the bottom.
- In the light look, the player's menus were white on white. Everything over the
  video is dark now, in either look.
- Buttons in the Live TV toolbar keep their margin when they wrap to a second line.
- Screen readers hear the name of every switch, card and slider.
- Posters without artwork: no thick frame, a readable name, and captions that
  aren't squashed. The empty box before "min left" is a play sign again.
- Back returns to the page a title was opened from. It used to be greyed out or
  skip a page, because opening a title wasn't remembered.
- Cancelling a video that is still loading returns to where it was started.
- On the first page, a note no longer runs under the Start watching button.
- Going into and out of full screen no longer squeezes or stretches the picture:
  it glides there in its own shape while the page darkens behind it.
- Size and quality labels on posters can be read in the light look.
- On the Watch party page, "Start party" no longer lands on top of the text of
  the card that is playing.
- Level loudness, Smooth motion and Blend frames in the player are switches, as
  they turn on and off. The round dots are kept for choosing one of several.
- Progress lines in Live TV and Downloads can be seen in the light look.
- Choosing a version of a film shows a few plain choices, with what each means
  and how soon it starts. The full list, filters and file names are one click
  away. File sizes show for more add-ons.
- Year in review is now **Stats**: the last 7 or 30 days, any year or all time.
  It counts everything watched here. It missed what was watched before the
  history began, and counted hours spent on pause.
- Resuming a video brings back the subtitles it had, without searching for them
  or announcing them again.
- Notes under the player's menus no longer have a crooked first line.
- The small play sign on Home's Up next and Coming up cards no longer runs into
  the text beside it.
- A thin line no longer shows where a picture meets its card on Home.
- A large interface size is held back in a small window, where the sidebar left
  almost no room for the page.
- Errors say what went wrong and what to do. They used to show technical text
  and web addresses, which could hold a key.
- Arrow keys go into an open dialog or menu. They used to stay on the page behind.
- Empty pages offer the next step: Home, Library, Following, Live TV and Watch
  together.
- Pressing Play uses what the title's page already found and began to download,
  instead of searching again.
- A direct or debrid link that goes silent is opened again, then renewed, then
  replaced by another version. Before, it could hang for ever.
- A torrent that can't restart is no longer retried every 30 seconds for ever.

### Fixed for movies, series and Live TV
- **A movie is never treated as a series.** A movie with a bonus clip counted as
  one: it offered "Episodes", "Next episode" and autoplay. Its extras now have
  their own heading and are downloaded only when you choose them, and your
  place in the movie is kept.
- Live TV no longer offers to sleep at "End of this video".
- Search puts the best match first, from your library and online together.
- "Movie" everywhere, where some pages said "Film".

### Fixed in accounts and imports
- The loading screen picks a title's logo or its name in plain letters once,
  and keeps it until the video plays.
- Debrid: "Off" and a cleared token really stop Sajilo using the account. A
  second service is asked when the first lacks the release or has a problem,
  and clean-up goes to the service that holds the file.
- Moving from Stremio brings every watched episode, the place in the last one,
  posters and titles you only started. Titles already here are joined, not
  added twice.
- **Trakt and Simkl work both ways, by themselves.** What you watch, your place
  and your Watchlist go out within a minute and come in every 15 minutes, and a
  sign-in renews itself. Before, nothing was ever sent. Simkl can't drop a
  title from its list without its history, so removals go to Trakt only.
- **Plex, Jellyfin and Emby** hear how far you got, and an older place there no
  longer replaces a newer one here. Jellyfin accounts without a password work.
- Network folders (WebDAV) are read with all their subfolders and again every
  30 minutes.
- Changing a setting no longer signs you out of services or removes servers
  added while the page was open.
- MDBList lists load. Anime lists hear about an episode left during its credits.

### Fixed in sources and subtitles
- Results from a Prowlarr or Jackett on your own computer can be played. Their
  download links were refused as "a local address".
- Subtitle languages match by the whole language, so Spanish, Portuguese and
  Chinese are found. A season pack gives the episode you are watching.
- "Find subtitles" uses its whole width, with every button in line.
- **"Find subtitles" finds the right film.** It searched by words and put the most
  downloaded first, so "Dune: Part Two" listed subtitles for the first Dune. It
  now asks for exactly the film, or the season and episode, you are watching.
- A movie no longer offers "One episode" there.
- Channel logos keep their shape and take a fraction of the memory.

### Fixed in casting
- **The subtitles you pick show on the TV**, and change there when you change
  them here. Before, the TV was given an address with no file behind it. The
  ones inside a video work once it has downloaded; until then Sajilo looks for
  separate ones in the same language.
- The remote no longer disappears while the TV plays on: a TV that refused to
  jump to your place counted as a failed cast.
- Your own files, and links only this computer can open, play on a TV.
- MKV files are announced as what they are, so more TVs accept them.
- The synopsis under the player no longer runs beneath the buttons.

### Fixed in profiles, phone and speech-to-text
- Changing profile while something plays or casts keeps your place with the
  person who was watching.
- Your own files can move to the phone, and a place reached on the phone no
  longer mixes with the TV's.
- Subtitles made from speech load only into the video they were made for, and
  the small gaps at the end of a video no longer stop them. Only the Small
  model can translate to English; the others now say so.

### Fixed in Live TV
- Playlists at home, behind a redirect or in an older encoding load.
- Only public channels are checked for being on. Checking a paid playlist
  opened many streams at once, which some providers block.

### Fixed in privacy and updates
- The VPN guard holds downloads from the first moment, not only after the VPN
  was seen once.
- Someone on a preview is offered the finished version.

### Fixed in backup and sync
- A backup made without tokens holds none: server and playlist addresses with a
  password inside are left out too.
- Importing brings settings you haven't changed here, every profile and the
  watching history. The same film saved under two ids is joined, not doubled.
- Cloud backups over 1 MB come back whole.
- Sharing with another device stops after ten wrong PINs.

### Fixed in playing
- **Hours watched are right.** Time on pause counted, and videos you stopped or
  skipped out of didn't count at all.
- A film could be deleted the moment it started, and then never play
  ("torrent is in empty state"). See 0.7.2.

### Settings
- "Reset" sits beside the tabs, and only when something was changed. "Advanced"
  is a card like the others and lists what is inside.

## [0.7.2] - 2026-12-25

### Changed
- **A new loading screen.** The title's logo sits over its picture and fills
  up as the video loads. One line under it says how many people are sharing
  the video and how fast it comes in. If it takes a while, a recap or the
  story shows at the bottom.
- **Slow torrents get proper time.** Sajilo waits a minute for a torrent to
  answer, and a minute without data while anyone is connected (30 seconds
  when nobody is). Before, it moved on after 10 to 20 seconds, or 6 seconds
  into a freeze. A slow source that still sends is kept for up to two
  minutes of freezing; you can switch yourself at any time.
- **Lighter in the background.** Sajilo no longer starts a second, hidden
  video player at launch. It was left from hover previews, which are gone.
- The log says how much of a slow frame was work and how much was waiting,
  so freezes can be traced.

### Fixed
- A film could be deleted the moment it started, and then never play
  ("torrent is in empty state"). Sajilo prepares two versions side by side,
  and both could get the same number, so clearing away the spare one removed
  the one being watched. If a torrent does go missing, it is loaded again at
  once instead of being retried forever.
- Backups made without tokens no longer hold the token or password of your
  media servers and network folders inside file addresses.
- The search box on Watch together is as wide as the cards under it. The
  ones in Settings and Live TV fill their space too.
- Buttons in popups have room around their text again, such as **Manage** in
  the phone popup at the bottom of the window.
- Subtitle sync, speech-to-text and seek-bar previews use the ffmpeg that
  comes with Sajilo. They looked only for one installed separately.
- Large libraries no longer run out of open files on macOS, which stopped
  torrents from loading and the torrent list from being saved.
- Other peers can connect again straight after one hangs up early. Each one
  used to block new connections for 10 seconds, sometimes for hours.
- The address shown for phones is right with a VPN on, and after joining
  another Wi-Fi while Sajilo is open.
- Windows: seek previews, phone playback, notifications and the
  metered-connection check no longer flash a console window.

### Removed
- `sajilo.local`: it didn't open reliably on other devices. Scan the code, or
  open the address shown (such as `http://192.168.1.20`).

## [0.7.1] - 2026-12-24

### Added
- **The computer watches along.** On the Watch together page, **Watch on
  this computer** plays the party's video here too and keeps it in step
  with the phones: pause, play or skip here and everyone follows; small
  drift closes by playing a touch faster or slower, big gaps by seeking.
  Starting a party while a video plays here starts it from where you are.
- **Reduce motion** in Settings → General: pages, posters, carousels and
  the player switch at once instead of sliding and fading.
- The stats overlay (`I` in the player) shows how long the video took from
  Play to its first frame, and how long each UI frame takes.

### Changed
- **Faster start**: Home shows your library in about a third of a second,
  instead of waiting seconds for the downloads to reload.
- **ffmpeg comes with Sajilo** on macOS and Windows, so phone playback, seek
  previews and subtitle timing work without installing anything. It is an
  LGPL build; on Windows, converting for phones uses Windows' own H.264
  encoder when x264 isn't there.
- **The Watch together page** now looks like the rest of Sajilo: a big
  heading, a card with the party's picture, who joined and a large code to
  scan, cards to pick what to watch (what's playing here first), and the
  connected phones in a side panel. A playing party's clock runs live.

- **Long pages scroll lighter.** Library, Search, Downloads, Following,
  episode grids and Watch together no longer lay out cards far off screen
  each frame, so big libraries cost only what shows.
- **Posters fade in** once their artwork loads instead of popping in over
  the colours.

### Fixed
- `http://sajilo.local` opens straight away. It used to announce this
  computer's IPv6 addresses too, which the server doesn't serve, so phones
  waited for those to time out and often gave up.
- The address button on Watch together shows "Copied" when clicked.
- A phone joining a paused watch party no longer starts it for everyone.
- A paused party stays paused when a phone has to restart its video after
  a skip.
- Play and pause for everyone now also work for parties started on a phone.
- A party started on the computer no longer depends on the page refreshing
  to stay open.

## [0.7.0] - 2026-12-17

> Note: On-the-fly video conversion for phones uses `ffmpeg` installed on the computer.

### Added
- **Sajilo on every phone in the house.** Turn on **Home sharing** (the
  phone button in the top bar, or Settings) and any phone, tablet or
  computer on your Wi-Fi can open `sajilo.local` (or the address shown) and
  get a phone-sized Sajilo: Home, Discover and Search, title pages with every
  season and episode, and a full-screen player. Videos are converted on the
  fly so they play with sound on iPhone and Android, and several phones can
  watch different things at once.
- **Profiles and guests.** A phone picks a profile and types its PIN, or
  comes in as a guest if you allow guests. Scanning the code on the computer
  signs the phone straight into the profile in use there. Profiles can find
  and get new shows and films from the phone, and the computer downloads
  them; guests only watch what's already in the library. Settings sets what
  each profile and guests may see.
- **Watch together.** Start a watch party from the player on a phone, and
  others on the same Wi-Fi join from their home page. With **Everyone
  pauses together** on, anyone's pause, play or skip is for everyone, and
  the phones stay within a quarter second of each other by playing a touch
  faster or slower instead of jumping. Off, the host leads and others may
  pause just for themselves. Watch parties work only on your home Wi-Fi for
  now.
- **Ask before new devices join.** With it on, a new device asks first, and
  a card pops up over whatever you're doing on the computer, video
  included, with Allow, Block and Later. Blocked devices never ask again;
  Settings lists allowed and blocked devices so you can unblock or forget
  them. Turn it off to let anyone on your Wi-Fi in.
- **A Watch together page** in the sidebar: pick something to watch and a
  big code appears for everyone to scan at once; play or pause it for
  everyone, and see which phones are connected and what each is watching.

### Changed
- **Faster frames.** The window no longer copies the whole library every
  frame; it shares what the app already worked out.
- **Phones that can't play a video's original picture** (some Android
  phones and newer TV-show encodes) now switch to a converted copy by
  themselves instead of waiting forever, and say so when a download is slow.
- **A short phone address:** `http://sajilo.local` where the computer
  allows it, otherwise a fixed port that stays the same.
- **Continue from your phone.** Play again on the computer after watching
  further on your phone, and Sajilo offers to jump to where the phone got
  to.

- **A new Home.** The numbers that matter up top (new episodes, airing this
  week, ready offline, free space), then two big cards: **Continue
  watching** with Resume and Episodes, and a red **Next to air** card with a
  live countdown and this week's days. The rest of what you're watching sits
  in an **Up next** panel, and **Coming up** shows one card per show
  instead of one per episode, with a link to the full calendar.
- **Calendar, Following and Library, redesigned to match.**
  - **Calendar:** the month big at the top, this week's count, and Agenda,
    Week and Month views. The week shows as seven day columns of cards. A
    red **Next to air** card with a live countdown sits beside them, with a
    small month you can click to jump to any week.
  - **Following:** its own page, one card per show saying whether a new
    episode is out, when the next one airs, or that no date is set yet.
    Each card has your progress and one button to play what's next. Filter
    by New, Airing or No date yet.
  - **Library:** big numbers for what's on this computer and in progress,
    shelves as tabs, and **Surprise me**, which shows a pick you can play,
    swap or close.

- **Numbers in the top bar.** Home, Following, Library, Calendar and
  Downloads show their few key figures in the top bar, split by thin lines,
  instead of big blocks on the page.
- **Movies and Series open with a spotlight.** A large card cycles through
  five trending titles you don't have yet, with Play and Details.
- **Title pages, rebuilt.** A faint backdrop, a large poster, genres you can
  click, square icon buttons for Watchlist, Favorite, Follow, Shuffle,
  Offline, Trailer and Share, and more room between the download buttons and
  the episodes.
- **Poster hover card.** Hovering a poster shows a card with the poster's
  top as a banner, the name, type, year, rating and a short summary.
- **Calendar Week and Month.** Both are one rounded panel with thin lines
  between days. The week shows poster tiles, with a green check on episodes
  already downloaded; the month shows small poster rows per day.
- **Home side by side.** Continue watching and Next to air are two separate
  cards. When Up next and Coming up are short, they share a row as two
  matching panels.
- **Streams list.** Each stream is a two-line card: a quality tile, what it
  is with tags like Top pick, then size, seeders and source.
- **Downloads.** What's on this device shows as a grid of cards with size and
  how long it stays offline; delete sits in the card's corner.

- **Settings, reorganized.** Four tabs (Playback, Sources, Downloads,
  General), each showing the few settings most people change, with the
  rest folded under **Advanced**. Related switches became one choice:
  "Play next episode" (Off, At the end, after 5/10/15 s), "Hide spoilers"
  (Off, Hide pictures, Hide pictures and titles) and "Download ahead"
  (None, 1, 2, 3 episodes, Whole show).
- **Search in Settings.** Type in the field at the top (⌘F) to find any
  setting by its name or a common word for it ("dub", "cache", "vpn"),
  including the ones that live in the player menu. Misspellings get a
  "Did you mean" suggestion.
- **Settings in the main search.** ⌘K now lists matching settings above
  titles; choosing one opens Settings with that search.
- **Sources as cards.** The Sources tab opens with one card per kind of
  source (your folders, media servers, add-ons, Live TV, debrid), each
  saying whether it's set up. Click one to open it, or use **Add a source**.
- **Skip intros: Off, Show a button, or Automatically.** Off is new and
  hides the Skip button; S still skips.
- **Interface size includes Compact,** in place of a separate switch.
- **Space used and the space limit are one block,** with a bar against
  the limit, or against the disk when there is none.
- **Reset to defaults** at the foot of the Playback, Downloads and General
  tabs, with Undo for 10 seconds. Sources, accounts, the download folder
  and VPN settings are never reset.
- **"Built in"** shows beside the TMDB key when the app already has one.

- **A shorter first run.** One page, two questions: your subtitle language,
  and where your films and shows come from (Stremio, an add-on link, a
  folder on this computer, or free live TV). Quality starts on Balanced
  1080p and disk space on 20 GB; both are in Settings.
- **Picture and sound in the player.** Picture enhancement (Sharp, Light,
  Anime) and smooth motion are on the player's Picture page; loudness
  levelling and audio sync share a new Sound page. They left Settings;
  searching Settings for them says where they are.
- **Picture and sound for one title.** The player's Picture and Sound pages
  have **Only for this title**: turn it on and that show keeps its own fit,
  enhancement, smooth motion and loudness levelling, while everything else
  keeps the default. Turn it off to go back to the default.
- **Speed is kept per title.** A show you watch at 1.25× starts at 1.25×
  next time, and a film you open after it plays at normal speed.
- **Errors offer a fix.** When something goes wrong, the message has one
  button for the most likely fix: Check add-ons, Check debrid, Check VPN,
  Open Downloads when the disk is full, Other channels when a Live TV
  channel is down, and so on.
- **Empty pages say what to do next.** Downloads offers Browse series, the
  stream list offers Open sources, and an empty genre offers Try again.
- **Subtitles stay off in languages you didn't pick,** even when a file marks
  that track as its default. Forced subtitles (signs, foreign lines) still
  show.
- **Shortcuts:** ⌘, (Ctrl , on Windows and Linux) opens Settings; ⌘1–⌘4 switch its tabs.
- **Mac menu bar:** Sajilo, File, View, Playback, Window and Help menus. Go to any screen, search, add media, go full screen, control playback, check for updates or report a problem from the top of the screen.
- **Hover cards and the launch screen** wrap descriptions at whole words.
- **Install without security prompts:** one line in Terminal or PowerShell
  (`scripts/install.sh`, `scripts/install.ps1`) installs the latest release
  with no "Keep anyway", "Open Anyway" or SmartScreen step.
- **See where downloads go.** The first run, the Downloads screen and
  Settings show the folder, with Change… and Show in Finder/Explorer. On
  Linux the default is now `~/Videos/Sajilo`, next to other video apps.
- **One scroll direction per gesture.** A sideways swipe over a row of
  posters no longer nudges the page up or down, and the other way round.
- **Light or dark.** The sun/moon button at the top right (or View →
  Switch Light/Dark on Mac) flips between the dark look and a new light one.
  Dark stays the default; the choice is remembered.
- **Privacy policy** in `PRIVACY.md`: no accounts, analytics or telemetry,
  and a list of every service Sajilo talks to for you.
- **A disk image for Mac.** Releases include `Sajilo-…-macos-….dmg`; drag
  Sajilo to Applications. The README leads with the installer files.

### Fixed
- **TVs are easier to find.** The search goes out three times and also asks
  for media renderers, so a TV isn't missed when one Wi-Fi packet is lost,
  and it looks a little longer. The Mac app now asks for Local Network
  access, and when macOS blocks the search it says where to allow it
  instead of "No route to host".
- **Casting no longer stops when the computer sleeps.** While a TV or phone
  plays, the computer stays awake to serve the video; the screen can still
  turn off.
- **Play button centred.** The play arrow on a paused video sat to the
  right of its circle; it is now centred at every size.
- **Bigger phone QR code.** The "Watch on your phone" code is about twice
  the size, with the white border phone cameras expect, so it scans first
  time.

- **Light corners on pictures.** Placeholder colours no longer show through
  the rounded corners of posters and stills.
- **Easier to read in the light look.** Grey text and the green, amber, red
  and blue status words are darker, so all text meets the WCAG AA contrast
  level on every background, in both looks.
- **Loudness levelling** can no longer be added twice to the sound.
- **Test notification** only shows in development builds.
- **Updates reopen the app.** After installing an update, the new version
  now opens by itself. Before, it handed off to the closing copy and quit.
- **Stremio import:** an add-on whose manifest has a `null` field (a missing
  logo or description) no longer stops the whole import with "invalid type:
  null". Each add-on is read on its own; one Stremio couldn't store is fetched
  from the add-on itself, and any that still fail are named. Films you marked
  watched by hand in Stremio come across as watched. All add-on answers now
  accept `null` anywhere, as Stremio does.
- **Deleting what's playing:** removing a title or download from the library
  while it plays in the mini player now stops it; the sound used to go on.
- **Many seasons:** a show with more seasons than fit beside "Episodes" gets a
  season picker instead of pills running under "n of m watched".
- **Notifications** work on macOS: they come from Sajilo (its name and icon,
  listed under Sajilo in System Settings → Notifications), show while Sajilo
  is in front too, and are on by default. "Finished downloads" now sends one;
  it never did.

### Removed

- The "Preview on hover" switch, which did nothing.

## [0.5.0] - 2026-12-12

### Fixed

- **One slow peer holding up the start of a video.** Each piece came from a
  single peer, so the first frame waited on whichever peer got it. Now up to
  two more peers help with the pieces the player needs next. Sajilo builds a
  patched copy of its torrent engine (librqbit) for this, with fixes still
  waiting upstream.
- **Streams that could stop the download.** An open stream no longer holds one
  of the engine's few slots for writing data.
- **The window freezing on a Mac short of memory.** Show artwork was kept at
  full size (some backdrops are over 5000 px wide), and every image seen
  stayed in memory. Artwork is now shrunk to 1280 px on download (and once
  for what's already cached), and loaded images are dropped when they pass
  256 MB.
- **Sound skipping back during playback** when the app stalled for a moment.
  The audio buffer is now 0.5 s instead of 0.2 s.
- **Library posters that never showed.** Posters found on Wikipedia have links
  ending in `?utm_source=en.wikipedia.org…`, so the cache took `org…` for the
  file type and saved them as `.img`, which the image loader refuses. The
  file type now comes from the link's path, and old `.img` files are cleared
  so they download again.
- **Subtitles in the wrong language.** Subtitle files shipped in a torrent went
  to the player in the torrent's order, so the first one (German, for Sintel)
  turned on. They now go in the order of your subtitle languages.
- **"TMDB Synced" in the status bar with no TMDB key.** It now says
  "Add-on Metadata" when there is no key.
- **A lowercase "this film" heading** above a film's streams. It now reads
  "Streams".
- **Full screen: other seasons missing from the episode list.** The player's
  episode menu only listed what the playing torrent held, so a one-season
  torrent showed no other season. It now lists every episode of the title, as
  the windowed drawer does. Choosing one the torrent doesn't hold finds a
  source for it and plays it.
- **Episodes marked watched when the stream stalled.** When a stream ran dry
  for a minute, the player reported the end of the file. Sajilo then marked
  the episode watched and skipped to the next one. Now an end more than 90 s
  (and 8%) before the real end, with the file not all downloaded, opens the
  video again where it stopped.
- **Endless spinners on dead sources.** A source that sends no file list in
  20 s (was 45 s), or no data for 10 s before the first frame, now hands over
  to the next source. Torrents you had already downloaded part of are watched
  too. Moving on from one of those keeps the download.
- **Episodes that never started loading.** The torrent engine let only 8
  streams be open at once, and a stream kept its slot until it ended. The
  reads that fetch the start and end of each source in a start-up race, plus
  pre-warms, could take every slot. The player, and any new source, then
  waited up to three minutes. Sajilo now allows 64. It also stops those reads
  once a video shows its first frame, or when its torrent is paused or
  dropped. A read that still waits gives up after 60 s instead of 180 s.
- **Stop-start playback on slow sources.** When a download can't keep up,
  the player now waits up to 8 s to build a buffer before it resumes, instead
  of stopping again a second later. Streams from Sajilo's own server no longer
  time out inside the player while they wait for data.
- **Playback stats** no longer count time from the previous video as watch
  time when a new one never started.

### Added

- **Player: pause and play show in the middle.** A round symbol swells and
  fades each time playback pauses or resumes, and a quiet play button stays
  while paused.
- **Player: what's playing, at the top.** Beside Back, the show's name and
  the episode (`S1 · E2  Episode name`) show whenever the controls do.
- **More peers, sooner.** Sajilo now listens for incoming peers, over TCP and
  uTP, on a port it remembers. It asks the router to open that port (UPnP).
  Behind a SOCKS5 proxy it still doesn't listen, so nothing gets around the
  proxy. If the port is taken, it uses another, then TCP alone, then no
  listener, so it always starts.
- **Public trackers.** Ten well-known public trackers are added to every
  torrent that isn't private, so peers and the file list turn up sooner than
  through the DHT alone. You can turn this off in Settings → Advanced → VPN Guard.
- Playback stats record whether a pre-warm or the standby source was used, whether a video resumed, how long the start-up race
  took, peers at start, piece size, and stream waits.
- `cargo run -p torrent --example stream_bench` measures stream start-up
  against public test films.

### Changed

- **Player top bar.** Back (or Exit full screen) is now a round button like
  Close, with the show's name next to it.
- **Cast menu lists TVs only.** The phone QR code has its own button; the
  Cast menu shows it only when a narrow window folds that button away.
- **The video you're watching comes first.** Pre-loading the next episode no
  longer shares the playing video's bandwidth: its next 16 MiB come before
  anything else. Small-piece torrents now get help from extra peers for the
  next 4 MiB instead of only the next four pieces.
- **Read-ahead sized by the video.** The player's stream fetches about 30 s
  ahead at the file's bitrate (32–256 MiB), so high-bitrate files keep a
  longer buffer. Background reads only fetch the part they need.
- **Faster sources win the start-up race.** A source now counts as ready only
  when it holds the opening of the video without gaps, so one with scattered
  pieces can't win and then stall at once. Once a source is ready, the others
  get one more second, and the one downloading fastest plays.
- **Quicker switch when a source stalls.** The runner-up of the start-up race
  stays ready for a minute, so a stall in that time switches to it at once.
  After that, Sajilo races the next few sources instead of trying one.
- **Stalled sources aren't blocked for good.** A source with no peers at all
  is skipped for a day. One that had peers but downloaded too slowly is only
  moved to the end of the list for a day. Sources you block yourself stay
  blocked until you unblock them.
- **Lighter releases first on a slow connection.** Once a stream has shown
  how fast your connection downloads, releases too big to keep up with it
  rank behind smaller ones of the same quality. It never picks a lower
  resolution for you.
- **The next episode starts sooner.** Near the end of an episode, Sajilo
  fetches the opening of the next one in the same torrent if it isn't there
  yet.
- **Slow but healthy sources are no longer abandoned mid-episode.** A freeze
  moves to the next source after 6 s only when no data is arriving. When data
  arrives but slower than the video plays, Sajilo waits until that has lasted
  25 s, and moves on after 30 s of waiting at most.
- **A stalled source is given up sooner when nothing is buffered.** Instead of
  a flat 60 s with no new data, the limit is 20 s plus the seconds of video
  still buffered, up to 60 s, so you stare at a spinner for less time.

## [0.4.2] - 2026-12-08

### Fixed

- **Windows: posters and thumbnails disappear once cached.** Images saved to
  the artwork cache were loaded from `file://C:/...`, which the image loader
  reads as the network path `\\C:\...`, so they failed. They now load from
  `file:///C:/...`; network-drive (`\\server\share`) paths work too.

## [0.4.1] - 2026-12-08

### Added

- **Arch Linux package:** `packaging/aur/sajilo-bin` (PKGBUILD, desktop entry,
  icon) for `yay -S sajilo-bin` once published to the AUR.
- **Share my add-ons:** Settings → Add-ons copies a `sajilo://addons?u=…` link
  that adds your add-ons to a friend's Sajilo after they confirm. It carries
  only add-on links whose URL is plain `https://host/manifest.json`; configured
  ones (whose links can hold settings or a debrid key) are left out and named.
  Nothing you've watched, your library or your keys go in it.
- The release TMDB key is now configured, so from this release posters and
  episode details work without setup (0.4.0 shipped without it).

### Fixed

- **"Sajilo couldn't start … Address already in use":** when the saved
  DHT port is taken (another copy or another torrent app), Sajilo now picks a
  free port instead of failing. Its DHT routing table moves from the cache file
  shared by every librqbit app into Sajilo's own `session` folder.
- **macOS 0.4.0 crashed at launch** ("Library missing": duplicate
  LC_RPATH in the bundled libmpv). The release build now removes repeated
  rpaths, signs each bundled library and fails if any duplicate is left.
- Windows CI: lint errors in Windows-only code (build script, sleep guard,
  link handler).

## [0.4.0] - 2026-12-07

### Fixed

- **Share on a title:** clicking it no longer freezes and crashes the app.
- **Continue watching ✕:** no longer flickers while the pointer is on it, and
  shows a hand cursor.
- **Starting another video:** the old one stops at once and the loading screen
  shows, instead of its last frame freezing until the new one starts.
- **Settings layout:** rows with several fields (stream rules, seeding,
  Gist and LAN sync, translation) stack under their description, and the
  VPN rows line up on the right.
- **Search by person:** films in an actor's row no longer touch, so ratings
  don't run into the next card's year.
- **Calendar:** the month grid always fits the window, and the week is now an
  agenda: a row per day with poster cards for its episodes.
- **Downloads:** the progress bar no longer covers the speed line, and rows
  are tall enough for their text.
- **Live TV:** the channel filter matches the height of the tabs beside it,
  with its text centred.
- **Phone QR code:** stays the same while it's on screen instead of changing
  every second.

- **Playback start UI freeze:** `mpv-events` now publishes live `PlayerState`
  over a `watch` channel so the UI never blocks on synchronous
  `mpv.get_property` calls per frame, and hover previews run property updates
  and `loadfile` off the UI thread.
- **Windows top-bar hover & shortcut chips:** show `Ctrl K` / `Ctrl+V` on
  Windows and Linux instead of `⌘K` / `⌘V`, and give the clear-search `✕`
  button an explicit accessibility label so hovering it doesn't expose a raw
  icon glyph to `accesskit`.
- **Windows ghost player controls:** `video.rs` now saves and restores OpenGL
  state around `mpv` rendering, disables `GL_SCISSOR_TEST` before clearing the
  FBO alpha channel, and calls `report_swap()` after rendering.
- **Windows artwork & thumbnails:** enabled `webp` image decoding, switched
  artwork caching to `reqwest` on the Tokio runtime with remote-URL fallback on
  failure, made `.part` file replacement Windows-safe, and normalized local
  `file://` URIs so Windows drive paths load properly.

### Added

- **Search filters:** All / Films / Series, with counts, and sorting by best
  match, newest or top rated.
- **Air times:** followed series get exact air times from TVmaze (no key
  needed), shown in your own time zone on the Calendar and Home. Days follow
  your local date. Clicking an upcoming episode opens it in its season.
- **Upcoming on Home:** a card per episode with its poster and whether it's
  out or already downloaded.

- **Anime releases in the search (D4):** for anime, your indexers are also
  searched by the show's Japanese and English names with a plain episode
  number, and releases named like `[Group] Show - 05` or batch packs
  (`01-12`) are recognised, including later seasons that restart their
  numbering. No anime tracker is bundled.
- **Subtitles from speech (E5):** in builds with the `whisper` feature, the
  player menu can make subtitles from a video's audio, in the spoken language
  or English. A speech model (574 MB or 488 MB) downloads only when you click,
  and counts toward storage. Subtitles can also be translated through your own
  LibreTranslate or Ollama server.
- **Usenet through TorBox (C4):**
  - Newznab indexers (added like Torznab ones) now give NZB results.
  - With a TorBox account, the best Usenet release races alongside the
    torrents and plays from TorBox's direct link when TorBox already has it
    cached. Nothing is left in the account when it doesn't.
- **Stored RAR releases stream (C4):** scene releases packed as uncompressed
  multi-volume RARs play directly, with seeking, without unpacking. RAR 4 and
  RAR 5 are read by our own parser; compressed or password-protected sets are
  refused.
- **Anime mode (D1–D4):**
  - Anime titles (Japanese animation on TMDB, or `kitsu:` / `anilist:` / `mal:`
    ids) are linked to their `AniList` chain (main run plus sequels, side
    stories skipped).
  - Finished episodes move the viewer's `AniList` and `MyAnimeList` lists
    forward: progress never goes back, and the last episode completes the
    entry. Requests stay under 25 a minute.
  - Sign-in: `AniList` uses its implicit grant with a pasted token;
    `MyAnimeList` uses OAuth2 PKCE with no secret.
  - `AniSkip` supplies opening and ending times when `IntroDB` has none.
  - TMDB seasons map to `AniList` cours whether TMDB lists one long season or
    split ones.
  - Sub / Dub per show on the title page.
  - Typeset (ASS) subtitles keep their own look for anime.
  - Optional "Anime4K for anime" switch.

- **Picture enhancement (E1):** Settings → Playback offers Off / Sharp (AMD
  FSR) / Light (AMD CAS) / Anime (Anime4K v4 Mode A). The shaders are the
  unmodified upstream MIT/Unlicense files, applied live through mpv
  `glsl-shaders`.
- **HDR (E2):** HDR→SDR tone-mapping (`bt.2446a`, `hdr-compute-peak`,
  perceptual gamut mapping), set best-effort so older libmpv still plays, and
  an HDR / HLG / DV badge in the player's top bar.
- **Smooth motion (E3):** `video-sync=display-resample`, with optional frame
  blending (`interpolation`).

- **Crash & rolling file logging:** panics now write a sanitized report with
  backtrace to `crash.log`, runtime logs rotate at ~5 MB in `sajilo.log`, and
  Settings → Advanced → About includes **Open log folder** and **Report crash on
  GitHub** buttons.
- **Windows CI & `--self-test`:** added a `windows-latest` CI job running
  `clippy`, `cargo test`, and `sajilo --self-test` (headless artwork URI and
  secret-redaction check).
- **Fix match UI:** unmatched or local-folder titles now show a **Fix match**
  pill on their detail page to search TMDB and re-link progress, and Library
  includes a **Needs a match** filter chip and shelf.
- **One-click Stremio migration:** import your Stremio add-ons, library, and
  watch progress from the Welcome wizard or Settings → Sources (credentials are
  used once and discarded immediately), or import an exported add-ons JSON list.
- **Storage meter & free-space guard:** Home now shows a calm storage summary
  (used space, total GB saved by deleting watched episodes, and free disk
  space), and Settings → Storage adds a **Keep free on disk** guard to pause
  background downloads before disk space gets low.
- **Stream rules engine & multi-debrid failover:** Quality profiles now support
  declarative `require`, `exclude`, `prefer`, and cross-addon deduplication
  rules, 4 built-in presets, a **Top pick** tooltip explaining why a stream won
  in the stream picker, and backup debrid accounts with automatic failover.
- **Jellyfin & Emby media servers:** connect Jellyfin or Emby servers in
  Settings → Sources to sync titles and watch state and direct-play streams
  alongside local files.
- **WebDAV & network shares:** connect WebDAV shares in Settings → Sources
  (`PROPFIND` listing and direct HTTPS streaming), alongside OS-mounted SMB/NFS
  folders.
- **Unified Library:** filter your library by source (`All sources`,
  `Your files`, `Servers`, `Downloaded`, `Streaming`), see `File` and `Server`
  badges on cards, and rank copies via `planner::best_copy`.
- **Watch-history log:** Sajilo now records completed and stopped playback
  sessions in `Library.history` (capped at 50,000 entries, and skipped during
  private sessions).
- **Trakt & Simkl two-way sync:** connect Trakt (device OAuth with QR code,
  dynamic `/users/settings` limits, and HTTP 420/429 handling) and Simkl (PIN
  OAuth with `/sync/activities`-gated sync) in Settings → Sources.
- **MDBList ratings & custom lists:** add a free MDBList API key in Settings →
  Sources to show IMDb, Rotten Tomatoes, Metacritic, Letterboxd, and Trakt
  rating pills (cached 7 days) and custom Home rows.
- **Backup, encrypted Gist sync & LAN sync:** export/merge `.sajilo-backup`
  bundles (secrets stripped by default), sync client-side
  `ChaCha20-Poly1305`-encrypted backups to your own secret GitHub Gist, or pair
  devices on Wi-Fi with a 6-digit PIN in Settings → Advanced → Backup & Sync.
- **Continue on phone QR handoff:** player bar now includes a **Continue on
  phone** button with a `?t=<secs>` QR code pointing to the LAN web player,
  and automatically pauses local `mpv` once playback starts on the phone.
- **Spoiler shield & "Previously on" recap:** unwatched episode stills are
  dimmed with click-to-reveal synopses (plus optional title masking in Settings
  → Playback & Subs), and resuming a series after more than 7 days shows a
  **Previously on** recap on the launch screen.
- **Calendar page & OS notifications:** added a Week/Month **Calendar** page
  in the sidebar for followed series air dates, plus opt-in OS-native
  notifications for new episodes, ready downloads, and reminders in Settings
  → Advanced → Notifications.
- **Plex Media Server:** connect Plex servers via `plex.tv` PIN sign-in or
  direct `X-Plex-Token` in Settings → Sources to sync movies, shows, and watch
  state and direct-play streams alongside local files.
- **VPN Guard:** bind torrent traffic to a specific VPN interface (`utun*`,
  `wg*`, `tun*`, TAP/Wintun) and/or a `socks5h://` proxy in Settings →
  Advanced → VPN Guard, automatically pause all torrent sessions when the chosen
  interface drops (with a persistent **"VPN is off: downloads paused"** banner),
  and run an opt-in IP leak check via `api.ipify.org`.
- **Download scheduler & seeding policy:** set a local-hour background
  download window (supporting overnight wraps like 23:00 → 06:00), pause
  background downloads on OS-reported metered connections, and configure
  automatic seeding limits (`Off`, `Until ratio`, or `For hours`) in Settings →
  Storage → Schedule & Seeding.
- **MIT Subtitle Auto-Sync & SubDL:** added **"Sync to speech"** in the
  player's Audio & subtitles menu (`earshot` minGRU VAD + `rustfft`
  cross-correlation + RANSAC drift fitting for both constant offsets and
  23.976/25 fps framerate drift), plus optional BYOK **SubDL** search & ZIP
  extraction in Settings → Sources.

## [0.3.0] - 2026-12-07

### Changed

- Player menus rebuilt as two consistent menus. **Audio & subtitles** holds
  the audio and subtitle tracks, with Timing and Style pages, Search online and
  Load from file. **Settings** holds Speed, Picture, Audio sync, Sleep timer
  and Intro, each showing its current value, plus Mini-player, Float on top,
  Screenshot and Keyboard shortcuts. The control bar drops from ten buttons to
  six, and every menu shares one width, header, row height and card style.
- **Watched when you move on, not at 90%.** An episode is marked watched when
  you leave it (switch episode, press Next or Skip credits, stop, close the
  player, or reach the end) and only if you were in its end credits. The
  credits come from the file's chapters or IntroDB, else the last 5%. Nothing
  is marked while it plays, so "Watched" no longer appears early. The
  "Counts as watched at" setting is gone.
- **Continue watching** is one row instead of Continue watching plus Next up:
  wide cards with the episode's own picture, progress inside the picture,
  "S6 E13 · Name" and the time left. A click plays it, the ✕ on hover
  removes it from the row, and right-click has "Go to show".
- **Episodes:** in the player's menu, a blue ring means not downloaded (it
  fills as it downloads), a green ring downloaded, and a tick watched,
  instead of status text. Next to the player, the Episodes button opens the
  side panel, whose rows, season header and season arrows were redrawn.
- The Intro row in the player's Settings says where the intro came from
  (chapters, IntroDB or yours). IntroDB now comes before your own marker, so
  the marker only fills in for episodes IntroDB doesn't know.
- A Home button in the player page's top bar, a tidier Cast menu, the same
  header spacing in every player menu, and a thinner, quieter scroll bar.

### Added

- Audio sync (audio delay) in Settings, and 0.25× speed.
- **Skip intro for most episodes:** when a file's chapters don't mark the
  intro, recap or credits, Sajilo looks them up on
  [IntroDB](https://introdb.app) by IMDb id and episode. The file's chapters
  still come first and your own intro marker fills in after, and times that don't fit the
  file are ignored. Answers are cached for 30 days. You can turn this off with
  Settings → Playback → "Look up intros online".
- "Skip intros automatically" (off by default) jumps past intros and recaps
  without a click.
- **Next-episode countdown:** once the credits start, the Next episode card
  counts down ("Next episode in 8") and plays it. Click anywhere else on the
  video to keep watching the credits. Pausing holds the countdown. Choose Off,
  5, 10 (default) or 15 seconds in Settings → Playback.
- **Second subtitle:** show two subtitle languages at once, one at the top and
  one at the bottom (Audio & subtitles → Second subtitle). Each title remembers
  it for its next episodes, like the first track.
- **Remembered sync:** subtitle timing and audio sync are kept for each video,
  and carry on to the other episodes of the same release. Other videos start
  at zero instead of inheriting the last video's offsets.
- **Jump length:** choose 5, 10 (default), 15 or 30 seconds for J, L and the
  round jump buttons in Settings → Playback. The number on the buttons and the
  shortcuts list follow it. The arrow keys still move 5 seconds.

### Fixed

Resume and seek audit. Each path was checked; these were wrong:

- A film or episode played from an add-on link and left in its credits
  resumed in the credits. All three ways of starting a video now share one
  resume rule, and none resumes in the last 5%.
- A video stopped in its last 5% without being marked watched (possible with
  a high "watched at" setting) dropped the title from Continue watching. It
  now offers the next episode.
- Seeking into a part not downloaded yet froze the picture with no sign of
  progress. A "Loading…" pill now shows once a seek takes longer than 0.4 s.
- While casting, a TV reporting 0:00 (loading, or after it stops) wiped the
  saved position.

Already correct and left alone: progress is saved every 2 seconds while
playing and once more on quit, so a crash or sleep loses at most 2 seconds.
Switching source and failing over resume from the saved position, and the
mini-player uses the same playback as the full player.

Speed and window fixes:

- Continuing a series could take 15 to 25 seconds to start. Deleting a
  watched episode also threw away the torrent piece it shares with the next
  one, so the next episode's first megabytes downloaded again, and on exFAT
  drives (no sparse files) writing them first refilled the deleted episode
  with 1.4 GB of zeros. A watched episode now stays on disk until the episode
  sharing its piece is watched too.
- Dragging along the seek bar sent a frame-exact seek every frame, and they
  piled up. Dragging now makes quick keyframe seeks at most 10 times a second
  and lands exactly where you let go.
- Seek-bar previews come about 5 times faster, and the nearest ready frame
  shows while the exact one loads.
- Float on top from full screen left a black full-screen window with the video
  in one corner. It now leaves full screen first, then floats.
- The floating window has its own controls sized for it: back to the window,
  close, jump back, play, jump forward, and the seek bar with times. Drag the
  video to move the window; double-click to go back.
- After a short page in a player menu, the menu stayed short and longer pages
  spilled down over the control bar. Each menu now resizes to its page and
  always opens above its button.
- Continuing a video already on disk no longer covers the loading screen with
  a huge spinning circle.

## [0.2.0] - 2026-12-06

### Added

- **Player:** keyboard shortcuts for everything, mouse-wheel volume, 10-second
  jumps, retry after a failed start, remembered volume and window size.
- **Desktop integration:** the screen stays awake while playing, a second
  launch focuses the running window, media keys and the system "Now Playing"
  controls, float-on-top player, and a choice of screen for full screen.
- **Watching habits:** sleep timer, "Still watching?" prompt, skip recap, intro
  markers, hide titles from Continue watching, private sessions (nothing
  recorded), and audio/subtitle choices remembered per profile.
- **Downloads page:** queue, pause, reorder and delete; download a whole season
  or the next N episodes; low-disk-space warning; notices when offline
  downloads expire.
- **Subtitles and stats:** subtitle colour and outline per profile and a fuller
  stats overlay.
- **Kids profiles:** filter by age certification.
- **Discovery:** search by actor and genre, typo-tolerant library search, genre
  pages, info cards on posters, and "Remind me" for upcoming titles.
- **Share links:** `sajilo://title/…` and `sajilo://watch/…?t=…` open a title or
  resume at a moment, on macOS, Windows and Linux.
- **Chromecast:** cast to Chromecast and Google TV devices alongside DLNA TVs,
  with play, pause, seek, subtitles and progress saving.
- **Accessibility:** screen readers announce icon buttons, cards, posters,
  switches and player controls by name; a focus ring follows keyboard
  navigation.
- **Intel Macs:** a separate `macos-x64` package; the updater picks the right
  one.

### Changed

- On Linux, copies installed by Flatpak, Snap, AppImage or a package manager
  point to the release page instead of replacing themselves.
- Release packages include `THIRD_PARTY_NOTICES.md` and the bundled mpv
  licenses. Settings shows TMDB attribution.
- Signing and notarization steps exist in the release workflow, switched off
  until certificates are added.

## [0.1.1] - 2026-12-05

### Changed

- Refreshed desktop navigation, title pages, search, profiles, and player sidebars.
- Added hover Play in search and automatic stream selection from title pages.
- Added animated playback previews with story and cast views.
- Stream providers return independently when the title ID is known.

### Fixed

- Narrow stream drawer rows and filter layouts.
- Hover Play shifting adjacent search results.
- Episode queues showing only files from the current torrent.
- Slow display checks incorrectly triggering a sleep pause.



- Streamlined zero-jargon UX (`streamlined-ux`):
  - **First-run Welcome Wizard**: skippable 3-step setup on fresh installs (Sources, Quality preset, Disk cache limit).
  - **Basic / Advanced Settings**: streamlined Basic tabs (Sources, Playback & Subtitles, Storage & Offline with storage usage bar and one-click **Clear watch cache**, Profiles) with power-user Torznab server and JSON indexer templates under Advanced.
  - **Plain-English Stream Picker & Status Copy**: human-readable stream rows (`4K HDR · 5.4 GB · Fast · Add-on`) with an optional **Show file names** toggle, three built-in quality presets (`Balanced 1080p`, `Best 4K HDR`, `Data Saver 720p`), and calm status/failover copy.
  - **Managed Offline / Travel Mode**: 1-click **Download for Offline** with selectable auto-expiry (7 days, 30 days, Until removed) enforced by cache eviction, plus an **Offline** toggle and automatic offline detection filtering Home and Library to locally ready files.
  - **Title Page Depth**: TMDB Cast & Crew row (click to search filmography), **More Like This** carousel, and opt-in **Watch Trailer** button.
  - **Desktop Mini-Player (PiP) & Player Ergonomics**: borderless always-on-top draggable Mini-Player window (`P` or toolbar button) that restores the previous window size/position, hover tooltips on all player icons, and a `?` keyboard shortcut cheat-sheet overlay.
  - **Local Household Profiles**: multiple local profiles (with optional Kids/NSFW Live TV filter) keeping separate Continue Watching, Watchlist, Favorites, Follow lists, and watch history while sharing downloaded files and sources.
- Search page for your own indexers: Torznab APIs (Jackett, Prowlarr or a
  tracker's own) and torrent RSS feeds, added in Settings or imported from
  Prowlarr in one go, each with a **Test** button. All are searched at once;
  duplicates are merged (by info hash, else name and size) with every source and
  original link kept. Filter by TV or Movies, sort by best match, seeders or
  size, page through results, and **Play** a result straight away or add it to My
  Library. Sajilo includes no indexers.
- Torznab server: Sajilo can serve the merged search as a Torznab API on
  `127.0.0.1` (off by default, port 9118, with its own API key) for Sonarr,
  Radarr or Prowlarr.
- In-app updates: Sajilo checks GitHub for a new release on start and offers
  **Update & restart**; Settings shows the version and a **Check now** button.
- TMDB episode names and stills on episode cards; release builds can include a
  TMDB key (`TMDB_API_KEY` repository secret) so artwork works without setup.
- Stremio add-ons: install any add-on by its manifest link (`https://` or
  `stremio://`), with **Configure**, **Test**, enable and remove in Settings.
  Sajilo includes no add-ons. Their catalogs appear as rows on Discover, their
  streams in the stream picker, and their subtitles in the subtitle search.
- Title-first Search: films and series from TMDB and add-on catalogs as posters;
  the raw indexer search moves to a Torrents tab. Each title has its own page with
  seasons, episode names and stills (unwatched ones veiled against spoilers).
- Stream picker on every film and episode: add-on streams and indexer releases in
  one ranked list, copies already downloaded first, with 4K / 1080p / 720p /
  Cached / Add-ons / Indexers filters. Season packs play the right episode, with a
  file picker when it can't tell. Direct (HTTP) streams play in the mini player.
- Library page: every title as a poster grid, sorted by recently watched,
  recently added, A–Z or what's downloaded, with Watchlist and Favorites shelves
  and **Random pick**. Right-click a title to keep it downloaded, mark it watched
  or remove it.
- Home leads with **Continue watching**, **Next up** and **Your watchlist**.
- Optional space limit: past it, the least recently used downloads are deleted;
  titles marked Keep downloaded are never touched and progress is always kept.
- Player: an episode list, picture size (fit, fill or stretch, remembered), and
  the clock time the video ends.
- Live TV (TV tab + Settings → Live TV): one-click **iptv-org public directory**
  and custom M3U/M3U8 URL or file support, 24h disk catalog cache, smart lazy
  liveness probing with 24h offline filtering, favorite/recent channels, and a
  **LIVE** player bar with a channel-switcher drawer and automatic stream fallback.
- Player: an episode list, picture size (fit, fill or stretch, remembered), the
  clock time the video ends, and a **Cast** menu to hand playback off to local
  DLNA TVs (with Play/Pause/Seek remote controls and **Move back to Laptop**) or
  phones and tablets via a scannable QR code and self-contained LAN web player.
- Opt-in LAN streaming (Settings → Playback): binds a tokenized local network
  stream and subtitle server (SRT and WebVTT, with DLNA `HEAD`/`Range` and
  caption headers) and syncs TV and mobile browser progress back to the library.
- Appearance settings: interface size from 75% to 175% and a compact density;
  press `/` to search your library from anywhere.
- Quality profiles (Settings → Quality profiles): resolutions in order, size
  and seeder limits, and words to reject or prefer. Each title can use its own
  profile; streams are ranked by it. **Auto-Play** starts the best match
  without opening the picker.
- Failover: a stream that gains nothing for 60 seconds (even with no peers), or
  whose file list never arrives, is blocked and the next acceptable stream
  plays, with an Undo. Block or unblock releases from the picker; Settings
  lists every block.
- Subtitles: size, position, backdrop opacity and native `.ass` styling, saved
  as defaults with optional overrides per title. Missing subtitles are found
  and loaded from your add-ons by themselves.
- Follow a series to get its new episodes as they air: Sajilo fetches newly
  aired episodes and the next few after where you are, never the whole back
  catalog. Home shows an **Upcoming** calendar for followed series, and the
  Library has a **Following** shelf. Follow is separate from Watchlist.
- Indexer templates: export indexers as a Sajilo template (JSON, versioned)
  without keys or credentials, and import them on another computer.
- Ratings on posters: the IMDb rating from a metadata add-on, or the TMDB score.
- Discover rows can be moved up or down and hidden; a **Because you watched**
  row recommends titles like the one you watched last.
- Binge mode: the next episodes come from the same release group when a single
  episode was streamed, and the player hands off to them without a pause.
- **Skip intro** and end-credit detection from chapters; a **Level** loudness
  setting; each title remembers its audio and subtitle tracks.
- Packs of several seasons or a whole series are accepted.
- Loading a torrent shows file-check progress and a **Retry** button.
- Watched episodes that were deleted can be played again from their torrent.

### Changed

- New look: a darker blue-grey theme with a single crimson accent, cleaner type,
  and a new app icon.
- The library is now organised by title (film or series) rather than by torrent,
  so progress follows a title across downloads and streams. The old
  `library.json` is converted on first start and kept as `library.v1.json`.
- Hover previews on Home cards are now off by default (Settings → Appearance).
- Each page remembers where you scrolled.
- The start and end of a video are fetched first, so playing and seeking
  begin sooner; fast resume keeps working after watched episodes are deleted.
- Home shows one card per title, opening every season, and the player's
  episode list is redesigned.

## [0.1.0] - 2026-12-03

First release, with packages for macOS (Apple silicon), Windows (x64) and Linux (x64).

### Added

- Desktop app (`sajilo`) with a library of shows and an episode list.
- Streaming from torrents into a built-in mpv player, starting before the download finishes.
- Downloads the next episodes ahead while you watch and deletes watched ones; each
  show can override how many episodes to fetch ahead.
- Pick which videos to add from multi-file torrents.
- YouTube-style player: seek bar with thumbnail previews, 5-second arrow-key skips,
  next-episode button at the end credits, subtitle and audio track menus, speed,
  screenshots, full screen and a mini player.
- Muted hover previews on home cards, posters and details from TVmaze and Wikipedia
  (TMDB optional), and a Settings page.
- Resume position, autoplay of the next episode, and watched tracking.

[Unreleased]: https://github.com/SurajAdhikari01/sajilo-player/compare/v0.8.3...HEAD
[0.8.3]: https://github.com/SurajAdhikari01/sajilo-player/compare/v0.8.2...v0.8.3
[0.8.2]: https://github.com/SurajAdhikari01/sajilo-player/compare/v0.8.1...v0.8.2
[0.8.1]: https://github.com/SurajAdhikari01/sajilo-player/compare/v0.8.0...v0.8.1
[0.8.0]: https://github.com/SurajAdhikari01/sajilo-player/compare/v0.7.2...v0.8.0
[0.7.2]: https://github.com/SurajAdhikari01/sajilo-player/compare/v0.7.1...v0.7.2
[0.7.1]: https://github.com/SurajAdhikari01/sajilo-player/compare/v0.7.0...v0.7.1
[0.7.0]: https://github.com/SurajAdhikari01/sajilo-player/compare/v0.5.1...v0.7.0
[0.5.1]: https://github.com/SurajAdhikari01/sajilo-player/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/SurajAdhikari01/sajilo-player/compare/v0.4.2...v0.5.0
[0.4.2]: https://github.com/SurajAdhikari01/sajilo-player/compare/v0.4.1...v0.4.2
[0.4.1]: https://github.com/SurajAdhikari01/sajilo-player/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/SurajAdhikari01/sajilo-player/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/SurajAdhikari01/sajilo-player/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/SurajAdhikari01/sajilo-player/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/SurajAdhikari01/sajilo-player/releases/tag/v0.1.0
