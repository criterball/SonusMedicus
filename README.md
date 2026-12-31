# SonusMedicus

A sound editor that a complete beginner can use, with the tools an expert expects. "Sonus medicus" is Latin for "sound doctor".
Free software, GNU GPL version 3. Written in Rust. For Windows 10 and 11 now; macOS and Linux are planned, perhaps Android later.

![Two sounds open](docs/screenshots/windows-overlap.png)

**This is an early version (0.1.0).** Opening, editing, playing, recording and saving work. Many effects can be looked at already
but do not work yet; the program says so where that is the case.

## What works
- **Open** MP3, WAV, M4A (AAC, ALAC), AAC, FLAC, OGG, AIFF, CAF, and the sound of MP4 and MKV films. Not yet: OPUS, WMA.
- **Save** as WAV (24 bit), FLAC, MP3 and AIFF. Not yet: M4A, OGG, OPUS.
- **Record** a microphone, line in, everything the computer plays, or one program alone: a browser, a game, a player
  (single programs: Windows 10 version 2004 or later). Several sources at once, mixed or each for itself. Every source shows how loud
  it is right now, and "Find it for me" listens for five seconds and ticks the one with sound.
- Several sounds at once, as tabs or as windows inside the program.
- Cut, copy, paste, mix, delete, keep only this, undo and redo, zoom.
- Louder / quieter, best loudness, fade in, fade out, silence, backwards, swap left and right.
- Needle meters, moving pictures of the sound, themes, letters (also one for easy reading), a simple and a full view.
- The full view has a toolbar you can arrange: choose the buttons and drag them into your order.

## What comes next
Removing hiss, humming and clicks, "Fix my recording", listening before and after, equalizer, compressor and the other effects,
separating singer and music, more file kinds, macOS and Linux.

## Good to know
- No installation. Settings are kept in the folder `SonusMedicusData` beside the program. Nothing is sent anywhere.
- The microphones listen only while the Record window is open.
- Recordings are kept in memory until you save them: about 23 MB for each minute and source.
- Windows may warn about an unknown publisher, because the program is not signed.

## Building
With a current Rust (made with 1.98): `cargo build --release` in `app`. `scripts/build-x64.sh` makes the published Windows program.
`cargo test` runs the tests, `SonusMedicus --record-selftest` tests recording with a tone too quiet to hear.

## Thanks
Made with Claude (Anthropic). Letters: Inter, Atkinson Hyperlegible, JetBrains Mono (SIL Open Font License). Icons: Tabler Icons (MIT).
MP3 files are made by LAME (LGPL). All libraries with their licences: `app/licences/THIRD-PARTY.txt`.
