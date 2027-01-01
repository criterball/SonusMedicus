//! Every effect once: its plain name, its studio name, what it does, its knobs and ready-made choices.

use crate::icons;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Volume, FadeIn, FadeOut, Level, Silence, Reverse,
    Hiss, Hum, Clicks, Restore, Voice,
    Equalizer, Compressor, Limiter, Gate, Echo, Room, Speed, Pitch, Swap,
    NoVoice, SplitParts, SmartVoice,
}

pub struct Knob {
    pub name: &'static str,
    pub studio: &'static str,
    pub from: f32,
    pub to: f32,
    pub start: f32,
    pub unit: &'static str,
}

const fn k(name: &'static str, studio: &'static str, from: f32, to: f32, start: f32, unit: &'static str) -> Knob {
    Knob { name, studio, from, to, start, unit }
}

pub struct Effect {
    pub kind: Kind,
    pub icon: &'static str,
    pub name: &'static str,
    pub studio: &'static str,
    pub group: &'static str,
    pub what: &'static str,
    pub knobs: &'static [Knob],
    pub presets: &'static [(&'static str, &'static [f32])],
    /// Needs the optional AI download.
    pub ai: bool,
}

pub const GROUPS: [&str; 4] = ["Loudness", "Clean and restore", "Tone and space", "Voice and music"];

pub const ALL: &[Effect] = &[
    Effect { kind: Kind::Volume, icon: icons::LOUDER, name: "Louder or quieter", studio: "Change volume", group: GROUPS[0], ai: false,
        what: "Turns the chosen part up or down.",
        knobs: &[k("How much", "Gain", -24.0, 24.0, 6.0, "dB")],
        presets: &[("A bit louder", &[3.0]), ("Louder", &[6.0]), ("A bit quieter", &[-3.0]), ("Quieter", &[-6.0])] },
    Effect { kind: Kind::Level, icon: icons::LEVEL, name: "Best loudness", studio: "Normalize", group: GROUPS[0], ai: false,
        what: "Makes the sound as loud as it can be without damaging it.",
        knobs: &[k("Loudest point", "Peak level", -12.0, 0.0, -1.0, "dB")],
        presets: &[("Safe for everything", &[-1.0]), ("Leave some room", &[-3.0])] },
    Effect { kind: Kind::FadeIn, icon: icons::FADE_IN, name: "Fade in", studio: "Fade in", group: GROUPS[0], ai: false,
        what: "Starts silent and gets louder.", knobs: &[k("Start at", "Initial level", 0.0, 100.0, 0.0, "%")], presets: &[("From silence", &[0.0]), ("From half", &[50.0])] },
    Effect { kind: Kind::FadeOut, icon: icons::FADE_OUT, name: "Fade out", studio: "Fade out", group: GROUPS[0], ai: false,
        what: "Gets quieter until it is silent.", knobs: &[k("End at", "Final level", 0.0, 100.0, 0.0, "%")], presets: &[("To silence", &[0.0]), ("To half", &[50.0])] },
    Effect { kind: Kind::Compressor, icon: icons::HISTOGRAM, name: "Even out loudness", studio: "Compressor", group: GROUPS[0], ai: false,
        what: "Brings quiet and loud parts closer together, so nobody has to reach for the volume.",
        knobs: &[k("Starts working at", "Threshold", -60.0, 0.0, -20.0, "dB"), k("How strong", "Ratio", 1.0, 20.0, 3.0, ": 1"), k("Reacts within", "Attack", 0.1, 200.0, 10.0, "ms"), k("Lets go within", "Release", 10.0, 2000.0, 150.0, "ms"), k("Make up loudness", "Make-up gain", 0.0, 24.0, 4.0, "dB")],
        presets: &[("Speech", &[-22.0, 3.0, 8.0, 120.0, 5.0]), ("Music, gentle", &[-18.0, 2.0, 20.0, 250.0, 2.0]), ("Radio voice", &[-28.0, 6.0, 3.0, 90.0, 9.0])] },
    Effect { kind: Kind::Limiter, icon: icons::GAUGE, name: "Stop distortion", studio: "Limiter", group: GROUPS[0], ai: false,
        what: "Catches the loudest moments before they crackle.",
        knobs: &[k("Never louder than", "Ceiling", -12.0, 0.0, -1.0, "dB"), k("Lets go within", "Release", 1.0, 1000.0, 60.0, "ms")], presets: &[("Safe", &[-1.0, 60.0])] },
    Effect { kind: Kind::Restore, icon: icons::CLEAN, name: "Fix my recording", studio: "Restoration chain", group: GROUPS[1], ai: false,
        what: "Removes hiss, humming and clicks in one go. If the whole sound is chosen, it also sets a good loudness.",
        knobs: &[k("How strong", "Amount", 0.0, 100.0, 50.0, "%")], presets: &[("Gentle", &[30.0]), ("Normal", &[50.0]), ("Strong", &[80.0])] },
    Effect { kind: Kind::Hiss, icon: icons::HISS, name: "Remove hiss and noise", studio: "Noise reduction", group: GROUPS[1], ai: false,
        what: "Takes away steady noise: tape hiss, a fan, wind in the distance. Finds a quiet spot by itself to learn the noise, so leave a moment without speech or music in the recording.",
        knobs: &[k("How strong", "Reduction", 0.0, 40.0, 14.0, "dB"), k("How much counts as noise", "Sensitivity", 0.0, 24.0, 6.0, "dB"), k("Smoothness", "Frequency smoothing", 0.0, 12.0, 3.0, "bands")],
        presets: &[("Light hiss", &[8.0, 5.0, 2.0]), ("Cassette tape", &[14.0, 6.0, 3.0]), ("Noisy room", &[22.0, 8.0, 5.0])] },
    Effect { kind: Kind::Hum, icon: icons::HUM, name: "Remove humming", studio: "Hum filter", group: GROUPS[1], ai: false,
        what: "Takes away the low buzz of mains power.",
        knobs: &[k("Mains power", "Base frequency", 50.0, 60.0, 50.0, "Hz"), k("Overtones", "Harmonics", 1.0, 16.0, 6.0, ""), k("How strong", "Depth", 0.0, 60.0, 36.0, "dB")],
        presets: &[("Europe, Asia, Australia", &[50.0, 6.0, 36.0]), ("America", &[60.0, 6.0, 36.0])] },
    Effect { kind: Kind::Clicks, icon: icons::CLICK, name: "Remove clicks and crackle", studio: "De-click", group: GROUPS[1], ai: false,
        what: "Repairs the pops and crackle of old records.",
        knobs: &[k("How many to catch", "Sensitivity", 0.0, 100.0, 50.0, "%"), k("Longest click", "Maximum length", 0.1, 10.0, 2.0, "ms")],
        presets: &[("A few pops", &[35.0, 2.0]), ("Old record", &[60.0, 3.0])] },
    Effect { kind: Kind::Gate, icon: icons::MUTE, name: "Silence between words", studio: "Noise gate", group: GROUPS[1], ai: false,
        what: "Mutes the pauses: everything that is quieter than your voice.",
        knobs: &[k("Quieter than", "Threshold", -80.0, 0.0, -45.0, "dB"), k("Opens within", "Attack", 0.1, 100.0, 3.0, "ms"), k("Stays open for", "Hold", 0.0, 1000.0, 180.0, "ms"), k("Closes within", "Release", 1.0, 2000.0, 200.0, "ms")],
        presets: &[("Speech", &[-45.0, 3.0, 180.0, 200.0])] },
    Effect { kind: Kind::Silence, icon: icons::SILENCE, name: "Make silent", studio: "Mute", group: GROUPS[1], ai: false,
        what: "Replaces the chosen part with silence. The length stays the same.", knobs: &[], presets: &[] },
    Effect { kind: Kind::Equalizer, icon: icons::EQUALIZER, name: "Bass and treble", studio: "Equalizer", group: GROUPS[2], ai: false,
        what: "Changes how deep, warm or bright it sounds.",
        knobs: &[k("Deep bass", "60 Hz", -18.0, 18.0, 0.0, "dB"), k("Bass", "170 Hz", -18.0, 18.0, 0.0, "dB"), k("Warmth", "400 Hz", -18.0, 18.0, 0.0, "dB"), k("Middle", "1 kHz", -18.0, 18.0, 0.0, "dB"), k("Clearness", "2.5 kHz", -18.0, 18.0, 0.0, "dB"), k("Treble", "6 kHz", -18.0, 18.0, 0.0, "dB"), k("Sparkle", "14 kHz", -18.0, 18.0, 0.0, "dB")],
        presets: &[("Flat", &[0.0; 7]), ("More bass", &[6.0, 5.0, 1.0, 0.0, 0.0, 0.0, 0.0]), ("Clearer speech", &[-9.0, -4.0, -1.0, 1.0, 4.0, 3.0, 0.0]), ("Brighter", &[0.0, 0.0, 0.0, 0.0, 2.0, 4.0, 5.0]), ("Telephone", &[-18.0, -14.0, 0.0, 5.0, 4.0, -14.0, -18.0])] },
    Effect { kind: Kind::Echo, icon: icons::ECHO, name: "Echo", studio: "Delay", group: GROUPS[2], ai: false,
        what: "Repeats the sound, like calling in the mountains.",
        knobs: &[k("Time between", "Delay", 10.0, 2000.0, 350.0, "ms"), k("How many repeats", "Feedback", 0.0, 95.0, 35.0, "%"), k("Echo loudness", "Wet level", 0.0, 100.0, 40.0, "%")],
        presets: &[("Mountains", &[700.0, 45.0, 45.0]), ("Quick slap", &[110.0, 10.0, 45.0])] },
    Effect { kind: Kind::Room, icon: icons::ROOM, name: "Put it in a room", studio: "Reverb", group: GROUPS[2], ai: false,
        what: "Makes it sound like a room, a hall or a church.",
        knobs: &[k("Room size", "Size", 0.0, 100.0, 45.0, "%"), k("Rings for", "Decay time", 0.1, 12.0, 1.8, "s"), k("How much room", "Wet level", 0.0, 100.0, 25.0, "%")],
        presets: &[("Small room", &[20.0, 0.6, 18.0]), ("Concert hall", &[65.0, 2.4, 28.0]), ("Church", &[95.0, 6.0, 38.0])] },
    Effect { kind: Kind::Speed, icon: icons::SPEED, name: "Faster or slower", studio: "Time stretch", group: GROUPS[2], ai: false,
        what: "Changes the speed. Voices keep their normal height.", knobs: &[k("Speed", "Rate", 25.0, 400.0, 100.0, "%")], presets: &[("A bit slower", &[85.0]), ("Half speed", &[50.0]), ("A bit faster", &[115.0])] },
    Effect { kind: Kind::Pitch, icon: icons::MUSIC, name: "Higher or lower", studio: "Pitch shift", group: GROUPS[2], ai: false,
        what: "Changes how high it sounds. The length stays the same.", knobs: &[k("Notes up or down", "Semitones", -12.0, 12.0, 0.0, "")], presets: &[("Deep voice", &[-4.0]), ("Chipmunk", &[8.0])] },
    Effect { kind: Kind::Reverse, icon: icons::REVERSE, name: "Play backwards", studio: "Reverse", group: GROUPS[2], ai: false, what: "Turns the chosen part around.", knobs: &[], presets: &[] },
    Effect { kind: Kind::Swap, icon: icons::SWAP, name: "Swap left and right", studio: "Exchange channels", group: GROUPS[2], ai: false, what: "The left speaker gets the right sound and the other way round.", knobs: &[], presets: &[] },
    Effect { kind: Kind::Voice, icon: icons::VOICE, name: "Clearer speech", studio: "Voice enhance", group: GROUPS[3], ai: false,
        what: "Less rumble, clearer words, even loudness. For interviews, lessons and voice notes.", knobs: &[k("How strong", "Amount", 0.0, 100.0, 50.0, "%")], presets: &[("Gentle", &[30.0]), ("Normal", &[50.0]), ("Strong", &[80.0])] },
    Effect { kind: Kind::NoVoice, icon: icons::NO_VOICE, name: "Remove the singer, quick", studio: "Centre channel cancel", group: GROUPS[3], ai: false,
        what: "Takes away what is in the middle of a stereo recording. Works at once, but some songs keep a rest of the voice.",
        knobs: &[k("How strong", "Amount", 0.0, 100.0, 100.0, "%"), k("Keep bass below", "Low cut", 20.0, 400.0, 140.0, "Hz")], presets: &[("Karaoke", &[100.0, 140.0])] },
    Effect { kind: Kind::SplitParts, icon: icons::STACK, name: "Split singer and music", studio: "Stem separation (AI)", group: GROUPS[3], ai: true,
        what: "Takes a song apart and opens the parts as new sounds; the song itself stays as it is. Needs about half as long as the song lasts. Works on this computer; nothing is sent away.",
        knobs: &[], presets: &[] },
    Effect { kind: Kind::SmartVoice, icon: icons::ROBOT, name: "Rescue a bad voice recording", studio: "Speech denoise (AI)", group: GROUPS[3], ai: true,
        what: "Pulls a voice out of traffic, wind or a noisy room. Not for music: everything that is no voice goes. Works on this computer; nothing is sent away.",
        knobs: &[k("How much noise goes", "Noise attenuation", 10.0, 100.0, 80.0, "%"), k("Clearer words, even loudness", "Voice enhance", 0.0, 100.0, 0.0, "%")],
        presets: &[("Natural", &[40.0, 0.0]), ("Normal", &[80.0, 0.0]), ("Everything but the voice goes", &[100.0, 0.0]), ("Normal and clearer", &[80.0, 50.0])] },
];

pub fn get(kind: Kind) -> &'static Effect {
    ALL.iter().find(|e| e.kind == kind).expect("every kind is in the list")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn list_is_sound() {
        for e in ALL {
            assert_eq!(ALL.iter().filter(|o| o.kind == e.kind).count(), 1, "{}", e.name);
            assert!(GROUPS.contains(&e.group));
            for (n, v) in e.presets {
                assert_eq!(v.len(), e.knobs.len(), "{} / {n}", e.name);
                assert!(v.iter().zip(e.knobs).all(|(v, k)| (k.from..=k.to).contains(v)), "{} / {n}", e.name);
            }
        }
    }
}
