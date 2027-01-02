# SonusMedicus

A sound editor that a complete beginner can use, with the tools an expert expects. "Sonus medicus" is Latin for "sound doctor".
Free software, GNU GPL version 3 or later. Written in Rust. For Windows 10 and 11, Linux and macOS.

![The window with a made-up song](docs/screenshots/simple.png)

> **Use it at your own risk.** Data may be lost, and your computer could be damaged. This is an early version (0.9.2), shared as it
> is, without any warranty and without support. Keep a backup of every recording and file that matters to you, and work on copies.
> Mind your ears and your speakers: start quietly.

## Why it exists
This app was made for its creator's own needs and wants. It had to look half decent, so it got some sexy interface tweaks to keep
boring tasks somewhat interesting. So be excellent to each other, and party on, dudes!

## Pictures
| | |
|---|---|
| ![Recording](docs/screenshots/recording.png) Recording: the whole recording so far runs along the bottom | ![Record options](docs/screenshots/record-options.png) Options, and your own level for the automatic start |
| ![Split into songs](docs/screenshots/split.png) One recording, many songs | ![Noise removal](docs/screenshots/effect.png) An effect: listen before and after |
| ![Full view](docs/screenshots/full-jet-mono-ice.png) The full view, in another look | ![Windows](docs/screenshots/windows-overlap.png) Several sounds at once |
| ![Convert files](docs/screenshots/convert.png) Many files into another kind at once | ![First page](docs/screenshots/start.png) The first page |
| ![AI tool](docs/screenshots/ai.png) An AI tool says what it wants to download, and from where | ![Settings](docs/screenshots/settings.png) Settings |

<sub>All pictures show made-up sounds and device names.</sub>

## State
- **Windows**: recording, playing and editing are in use by the creator, and being tested. Some newer parts (hearing yourself, softer
  music under speech) have been tested only automatically so far.
- **Linux**: new. Tested on Linux Mint 22.3 in a virtual machine without a real sound device: the window, files, playing, and recording the
  computer's sound and single programs. **Real microphones and speakers on Linux have not been tested yet.**
- **macOS**: less tested. The window, editing, files and AI tools were tried on macOS 26 on a virtual Intel Mac without a sound
  device. **Playing and recording on a Mac, and Macs with Apple processors, have not been tested yet.**

## What works
- **Open** MP3, WAV, M4A (AAC, ALAC), AAC, FLAC, OGG, OPUS, AIFF, CAF, and the sound of films: MP4, MKV, WebM, DVDs (VOB), MPG,
  television recordings (TS) and camcorders (M2TS, MTS); not DTS, and nothing that is copy protected. Old kinds too: AU,
  AC3, VOC (Sound Blaster), 8SVX (Amiga), 3GP and AMR (old mobile phones), and tracker music: MOD, XM, S3M, IT. On Windows also WMA and
  whatever else Windows can read. A file nobody knows can be opened as raw samples, with a best guess of how to read it.
- **Save** as MP3, WAV, FLAC, M4A, OGG, OPUS and AIFF, each with its options: quality, fineness, sample rate,
  channels and more. The usual options are good; a beginner need not touch them.
- **Record** a microphone, line in, everything the computer plays, or one program alone: a browser, a game, a player
  (single programs: Windows 10 version 2004 or later, and Linux). Several sources at once, mixed or each for itself. Every source shows how loud
  it is right now, and "Find it for me" listens for five seconds and ticks the one with sound.
- The Record window shows **needle meters and a spectrum** of what comes in, and has ready-made choices: Voice, Interview, Music,
  Old record, Cassette. Under "More options": rumble, humming, evening out loud and quiet, limiter, start with the first sound, stop
  after silence or after some time, one sound for each song. The untouched sound is always what is recorded; your options are used
  after Stop, and Undo takes them away.
- **Sound check** sets the level, **Pause** goes on later, **markers** (key M, then N to jump) remember places. Markers are
  saved in WAV, FLAC, MP3, M4A, Ogg, Opus and AIFF files; other players show them as chapters.
- **Learn the room noise** (three quiet seconds) and the noise is removed exactly. Also: quieter between words, softer s sounds,
  bass / clearness / treble, and keeping the last seconds from before Record was pressed (only if you switch it on).
- **Split into songs** (File menu): a long recording becomes many files. Pieces come from the pauses, from your markers, or from your
  own cuts; drag their edges, listen, give each a title (or paste the whole list), choose the form of the file names and the folder,
  and all are saved at once with title, artist, album, year and number inside. Files that are already there are never replaced.
  You choose the number of the first song and how many digits it has (1, 01, 001, 0001), so that every player sorts the files correctly.
- **AI tools**, optional and off until you allow them: *Split singer and music* (two sounds, or singer, drums, bass and the rest) and
  *Rescue a bad voice recording* (a voice out of traffic, wind or a noisy room). They run on your own processor; no sound leaves the
  computer. Each model is downloaded only when you press its button, which shows its size and source (166 MB and 8 MB); it lies in
  `SonusMedicusData/ai` and can be removed in the settings.
- While recording, the **whole recording so far** is drawn along the bottom, always fitted to the width, with your markers; yellow is too loud.
- The automatic start takes the level **you** choose: pull the line in the live bar (or let the program decide).
- While recording you can **hear yourself** in headphones, and music can get **softer while someone speaks**.
- Several sounds at once, as tabs or as windows inside the program.
- Cut, copy, paste, mix, delete, keep only this, undo and redo, zoom (also by pulling the edges of the frame in the small overview). Undo remembers only what a step changed, and moves old steps to
  the disk when they become too much for the memory; they vanish when the program ends.
- **Projects**: "Save project" keeps unfinished work in one file (`.sonus`): the sound in 24 bit, markers with names, the list of songs you
  began in "Split into songs", and the place where you were. Save as MP3 when you are finished. Undo steps are not kept. The file is a FLAC file with
  something added: renamed to `.flac`, other players can read the sound.
- **Markers can have names** (Shift+M); MP3, FLAC, WAV, M4A, OGG, OPUS and AIFF files keep them.
- **Convert files**: many files, or whole folders, into another kind at once, with their titles. Every file shows whether it worked.
- **Clean and restore**: "Fix my recording" in one go, or hiss, humming (it finds the exact place), clicks and crackle, and silence
  between words, each for itself.
- **Loudness**: louder / quieter, best loudness, fades, even out loudness (compressor), stop distortion (limiter).
- **Tone and space**: bass and treble, echo, room, faster / slower, higher / lower, backwards, swap left and right.
- **Voice and music**: clearer speech; the singer in the middle of a stereo song made quiet (karaoke).
- **Listen before and after** in the window of every effect, before anything is changed.
- **Title, artist, album, year and cover picture** are kept and can be changed (File menu), in every kind of file it saves.
- Needle meters, moving pictures of the sound, themes, letters (also one for easy reading), a simple and a full view.
- The full view has a toolbar you can arrange: choose the buttons and drag them into your order.

## What comes next
Tests with real sound devices on Linux and macOS, and a few more kinds of files.

## Good to know
- No installation. Settings are kept in the folder `SonusMedicusData` beside the program. No sound and no information about you is sent anywhere. The program
  goes to the internet only when you press the button that downloads an AI model.
- While you record, the computer and its screen stay awake. If a sound device goes away or the computer plays on another one, the program
  connects again by itself. Where the sound broke off is told after Stop and written to `SonusMedicusData/last-recording.txt`.
- "Convert files" on the first page (or File menu) turns many files into another kind at once. The old files stay, and nothing is overwritten.
- The microphones listen only while the Record window is open.
- While you record, a safety copy is written into `SonusMedicusData/recordings` once a second. It goes away when you save the
  recording or close it without saving. If the program or the computer fails, the next start offers it. It needs about 23 MB on
  the disk for each minute and source. While you record, no more than about 600 MB stay in memory, however long it takes; the Record
  window says how long the disk will last. Very long sounds stay on the disk after Stop, too.
- Windows may warn about an unknown publisher, because the program is not signed.

## macOS

- For Apple and Intel processors, macOS 11 or newer. Recording what the computer plays needs macOS 14.6; recording one single program
  works only on Windows and Linux.
- Open the disk image and drag SonusMedicus onto the Applications folder in it (or to a place of your own). The app is not signed by Apple, so the first start is
  refused: open System Settings, Privacy & Security, and choose "Open Anyway".
- There is also an installer (`.pkg`) that leads you through a few pages. It is new and has not been tried to the end yet; it is refused and allowed in the same way.
- Settings, recordings and AI models lie in `SonusMedicusData` beside the app. If the app is in the Applications folder, they lie in
  `Library/Application Support/SonusMedicus` of your user folder.
- macOS asks once whether the microphone and the computer's sound may be recorded. Use Cmd where this text says Ctrl.

## Linux
- For 64-bit Intel and AMD processors, and systems as new as Linux Mint 22, Ubuntu 24.04 or Debian 13 (glibc 2.39).
- **AppImage**: nothing is installed. Allow the file to run (Properties, Permissions, or `chmod +x`) and open it. Settings, recordings and
  AI models lie in `SonusMedicusData` beside it.
- **.deb**: open it with the software installer, or `sudo apt install ./sonusmedicus_0.8.0_amd64.deb`. SonusMedicus is then in the menu;
  its things lie in `.local/share/SonusMedicus` of your home folder. Removing the package leaves that folder alone.
- Recording what the computer or one program plays needs PipeWire or PulseAudio, which nearly every desktop has.
- Saving M4A and reading WMA and some others uses `ffmpeg`, if it is installed.

## Building
With a current Rust (made with 1.98): `cargo build --release` in `app`. `scripts/build-x64.sh` makes the published Windows program, `scripts/make-mac-app.sh` on a Mac the app and its disk image, `scripts/make-mac-pkg.sh` the installer,
`scripts/make-linux.sh` on Linux the .deb and the AppImage.
`cargo test` runs the tests, `SonusMedicus --record-selftest` tests recording with a tone too quiet to hear.

## Thanks
The AI tools use DeepFilterNet 3 by Hendrik Schröter and others (MIT or Apache 2.0) and Hybrid Transformer Demucs by Meta (MIT), in the
ONNX form by StemSplitio; they are downloaded from there and are not part of this program. They run with rten (MIT or Apache 2.0).
Made with Claude (Anthropic). Letters: Inter, Atkinson Hyperlegible, JetBrains Mono (SIL Open Font License). Icons: Tabler Icons (MIT).
MP3 files are made by LAME (LGPL), OGG by vorbis-enc, OPUS by opus-pure; amr-nb and amr-wb read phone speech, oxideav-ac3 Dolby Digital. Tracker music is played by the player of SonusCodicus, a sister program. All libraries with their licences: `app/licences/THIRD-PARTY.txt`.

## Licence
GPL-3.0-or-later, see `LICENSE`.
