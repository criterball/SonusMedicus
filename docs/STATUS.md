# STATUS

## 2026-12-31, evening: 0.1.0, wired
- files.rs: opening (symphonia) and saving (WAV, FLAC, MP3, AIFF) in the background; a file is written under `.part` and then renamed.
  flac.rs: own FLAC writer (the library tried first made files that others refused). ffmpeg reads them back bit for bit.
  Files made by ffmpeg open: MP3, OGG, AAC, ALAC, AIFF, CAF, WAV (float, 8 bit, ADPCM). OPUS and WMA: refused with a message.
- player.rs: playing with volume, balance, speed, loop. record.rs: sources with levels, several at once, single programs through the
  Windows process loopback, "Find it for me", `--record-selftest` (tone at -80 dB; opens no microphone).
- toolbar.rs: buttons and their order in the full view, changed by the user (pencil button or View menu).
- Sounds as tabs or as windows inside the program (Window menu). `--check FILES` says what is in files.
- Third-party licences: scripts/make-licences.py after every change of libraries.
Next: before / after listening; hiss, hum, clicks, "Fix my recording"; equalizer, compressor and the rest; M4A, OGG, OPUS saving;
singer and music; recording straight to disk (now in memory, lost when the PC fails); recording programs and the computer's sound on
macOS and Linux; app icon.

## 2026-12-31: started; window done, nothing wired yet (older entry)
Wishes of the user: classic editor look (inspiration, not a copy), needle meters with real lighting, usual themes + monospace,
simple for beginners and complete for experts, easy noise removal, restoration, vocal removal, optional AI downloads (off until allowed
in Settings), open and save MP3, WAV, M4A and others. GPL-3. Rust; Windows, macOS, Linux, later perhaps Android. GUI first, then wiring.
The name is SonusMedicus ("sound doctor", brother of DiscusMedicus), chosen by the user on 2026-12-31. Backup name: Sonarium. The project folder keeps its first name.

- app/src: app (window, commands, undo), picture (wave, overview, level bar, visuals), meter (needle meter), effects (list of all effects),
  dialogs, sound (samples + plain edits), theme, widgets, shot (draws pages into PNG without a window), softraster (shared).
- `effects::ALL` is the one list for menus, side bar and windows; `app::ready()` says which effects really work.
- Test pictures: `SonusMedicus --shot FILE --demo --windows overlap --full --play 20 --theme jet --lamp ice --visual water --dialog settings --size 1280x860`.
  `--test` never touches the settings file. Release: scripts/build-x64.sh in a fresh Git Bash, then copy to dist.

Next, in this order:
1. Open files (symphonia: MP3, WAV, M4A/AAC, FLAC, OGG, AIFF) with progress; play through the sound card (cpal); test silently.
2. Save: WAV, FLAC, MP3 first; question before closing unsaved work. M4A needs an AAC encoder whose licence fits GPL-3
   (check: the system's own encoder on Windows and macOS). Never overwrite the original without asking.
3. Record. 4. Before / After listening. 5. Hiss, hum, clicks, "Fix my recording". 6. Equalizer, compressor and the rest.
7. AI: splitting singer and music, speech rescue; check licences of models before choosing.
Known limits: undo keeps whole copies in memory (needs pieces for long files); "Mix" stops at the end of the sound.
