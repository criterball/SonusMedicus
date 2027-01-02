//! A sound editor: easy for beginners, complete for experts.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod ac3;
mod ai;
mod app;
mod big;
mod convert;
mod dialogs;
mod effects;
mod files;
mod film;
mod flac;
mod fx;
mod icons;
mod kept;
mod live;
mod split;
mod meter;
mod past;
mod picture;
mod player;
mod project;
mod old;
mod record;
mod rising;
mod save;
mod system;
mod tags;
mod settings;
mod shot;
mod softraster;
mod sound;
mod theme;
mod tunes;
mod toolbar;
mod widgets;

use app::{App, StartOptions};
use eframe::egui;

/// The name, as shown everywhere.
pub const NAME: &str = "SonusMedicus";

fn options(renderer: eframe::Renderer) -> eframe::NativeOptions {
    let mut v = egui::ViewportBuilder::default().with_title(NAME).with_app_id("sonusmedicus").with_inner_size([1280.0, 820.0]).with_min_inner_size([860.0, 600.0]);
    if let Ok(i) = image::load_from_memory(include_bytes!("../assets/icon_256.png")) {
        let i = i.into_rgba8();
        v = v.with_icon(egui::IconData { width: i.width(), height: i.height(), rgba: i.into_raw() });
    }
    #[allow(unused_mut)]
    let mut o = eframe::NativeOptions { viewport: v, renderer, centered: true, ..Default::default() };
    #[cfg(windows)]
    if renderer == eframe::Renderer::Wgpu {
        let mut setup = eframe::egui_wgpu::WgpuSetupCreateNew::default();
        setup.instance_descriptor.backends = wgpu::Backends::DX12;
        o.wgpu_options.wgpu_setup = eframe::egui_wgpu::WgpuSetup::CreateNew(setup);
    }
    o
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version") {
        println!("{NAME} {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    // Opens files and says what is in them.
    if args.first().is_some_and(|a| a == "--check") {
        for f in &args[1..] {
            match files::open(f.as_ref(), &files::Progress::default()) {
                Ok((s, note)) => println!("{f}: {} channels, {} Hz, {:.2} s, loudest {:.3} {} {}", s.ch.len(), s.rate, s.seconds(s.len()), s.loudest(0..s.len()), note.unwrap_or_default(), if s.tags.is_empty() { String::new() } else { format!("{:?}", crate::tags::Tags { cover: s.tags.cover.as_ref().map(|c| (c.0.clone(), vec![c.1.len() as u8])), ..(*s.tags).clone() }) }),
                Err(e) => println!("{f}: {e}"),
            }
        }
        return;
    }
    // Turns one file into another kind, by its ending, with the usual options.
    if args.len() == 3 && args[0] == "--convert" {
        let r = files::open(args[1].as_ref(), &files::Progress::default()).and_then(|(s, _)| {
            let end = args[2].rsplit('.').next().unwrap_or("").to_lowercase();
            let format = dialogs::FORMATS.iter().find(|f| f.1 == end).ok_or("Unknown kind of file.")?.0;
            save::save(&s, &save::Options { format, ..Default::default() }, args[2].as_ref(), &files::Progress::default())
        });
        if let Err(e) = r {
            println!("{e}");
            std::process::exit(1);
        }
        return;
    }
    // What a recording with this ready-made choice would become: --preset Voice IN OUT.wav
    if args.len() == 4 && args[0] == "--preset" {
        let r = files::open(args[2].as_ref(), &files::Progress::default()).and_then(|(sound, _)| {
            let o = live::Options::default().preset(&args[1]);
            let made = live::finish(vec![live::Track { name: String::new(), sound, gain: 0.0, mic: true, room: None }], &o, false, &[]).ok_or("Empty.")?;
            for (i, m) in made.iter().enumerate() {
                let to = if i == 0 { args[3].clone() } else { format!("{}-{}.wav", args[3], i + 1) };
                save::save(m.done.as_ref().unwrap_or(&m.raw), &save::Options { format: dialogs::FORMATS.iter().find(|f| f.1 == "wav").unwrap().0, ..Default::default() }, to.as_ref(), &files::Progress::default())?;
            }
            Ok(())
        });
        if let Err(e) = r {
            println!("{e}");
            std::process::exit(1);
        }
        return;
    }
    // Gets the files of an AI tool, as its button does: --get-model voice|parts
    if args.len() == 2 && args[0] == "--get-model" {
        match (if args[1] == "voice" { &ai::VOICE } else { &ai::PARTS }).download(&files::Progress::default()) {
            Ok(()) => println!("OK"),
            Err(e) => { println!("{e}"); std::process::exit(1) }
        }
        return;
    }
    // Singer and music apart (needs the model): --parts IN OUT-FOLDER [all]
    if args.len() >= 3 && args[0] == "--parts" {
        let p = files::Progress::default();
        let wav = save::Options { format: save::Format::Wav, ..Default::default() };
        let r = files::open(args[1].as_ref(), &p).and_then(|(s, _)| ai::split(&s, if args.len() > 3 { ai::Split::All } else { ai::Split::SingerAndMusic }, &p))
            .and_then(|l| l.iter().try_for_each(|(n, s)| save::save(s, &wav, &std::path::Path::new(&args[2]).join(format!("{n}.wav")), &p)));
        if let Err(e) = r {
            println!("{e}");
            std::process::exit(1);
        }
        return;
    }
    // One effect with its usual knobs (or the numbers that follow) on a file: --effect Hiss IN OUT.wav 14 6 3
    if args.len() >= 4 && args[0] == "--effect" {
        let p = files::Progress::default();
        let r = effects::ALL.iter().find(|e| format!("{:?}", e.kind) == args[1]).ok_or("Unknown effect.".to_string()).and_then(|e| {
            let mut v: Vec<f32> = e.knobs.iter().map(|k| k.start).collect();
            v.iter_mut().zip(&args[4..]).zip(e.knobs).for_each(|((v, a), k)| *v = a.parse().unwrap_or(*v).clamp(k.from, k.to));
            let (s, _) = files::open(args[2].as_ref(), &p)?;
            let t = std::time::Instant::now();
            let (s, _, note) = fx::apply(&s, 0..s.len(), e.kind, &v, &p)?;
            println!("{}: {:.1} s of work. {note}", e.name, t.elapsed().as_secs_f32());
            save::save(&s, &save::Options { format: save::Format::Wav, ..Default::default() }, args[3].as_ref(), &p)
        });
        if let Err(e) = r {
            println!("{e}");
            std::process::exit(1);
        }
        return;
    }
    // Records what the computer plays, without a window: --record SECONDS OUT.wav [STALL]
    if args.len() >= 3 && args[0] == "--record" {
        match record::unseen(args[1].parse().unwrap_or(5.0), args.get(3).and_then(|s| s.parse().ok()).unwrap_or(0.0)).and_then(|(s, report)| save::save(&s, &save::Options { format: save::Format::Wav, ..Default::default() }, args[2].as_ref(), &files::Progress::default()).map(|_| report)) {
            Ok(r) => println!("{}", if r.is_empty() { "Nothing unusual happened." } else { &r }),
            Err(e) => { println!("{e}"); std::process::exit(1) }
        }
        return;
    }
    if args.iter().any(|a| a == "--record-selftest") {
        match record::selftest() {
            Ok(t) => println!("PASSED\n{t}"),
            Err(t) => {
                println!("FAILED\n{t}");
                std::process::exit(1);
            }
        }
        return;
    }
    let has = |k: &str| args.iter().any(|a| a == k);
    let val = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let num = |k: &str| val(k).and_then(|v| v.parse::<f32>().ok());
    let start = StartOptions {
        demo: has("--demo"),
        full: if has("--full") { Some(true) } else if has("--simple") { Some(false) } else { None },
        theme: val("--theme"),
        face: val("--face"),
        lamp: val("--lamp"),
        visual: val("--visual"),
        letters: num("--letters"),
        zoom: num("--zoom"),
        windows: val("--windows"),
        dialog: val("--dialog").unwrap_or_default(),
        play: num("--play"),
        // The last word, if it is a file: "open with" from the desktop.
        file: args.last().map(std::path::PathBuf::from).filter(|f| f.is_file()),
        test: has("--shot") || has("--test"),
    };
    if let Some(file) = val("--shot") {
        let pair = |s: String, by: char| s.split_once(by).and_then(|(a, b)| Some([a.parse().ok()?, b.parse().ok()?]));
        let size = val("--size").and_then(|s| pair(s, 'x')).unwrap_or([1280.0, 820.0]);
        let events = args.windows(2).filter(|w| w[0] == "--click").filter_map(|w| pair(w[1].clone(), ',')).flat_map(shot::click).collect();
        if let Err(e) = shot::take(start, &file, size, num("--scale").unwrap_or(1.0), events) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    let mut chain = vec![];
    #[cfg(windows)]
    if !has("--gl") {
        chain.push(eframe::Renderer::Wgpu);
    }
    chain.push(eframe::Renderer::Glow);
    for r in chain {
        let s = start.clone();
        match eframe::run_native(NAME, options(r), Box::new(move |cc| {
            #[cfg(target_os = "macos")]
            system::quit_asks();
            Ok(Box::new(App::new(&cc.egui_ctx, s)))
        })) {
            Ok(()) => return,
            Err(e) => eprintln!("{e}"),
        }
    }
    std::process::exit(1);
}
