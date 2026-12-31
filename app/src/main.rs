//! A sound editor: easy for beginners, complete for experts.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod dialogs;
mod effects;
mod files;
mod flac;
mod icons;
mod meter;
mod picture;
mod player;
mod record;
mod settings;
mod shot;
mod softraster;
mod sound;
mod theme;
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
                Ok((s, note)) => println!("{f}: {} channels, {} Hz, {:.2} s, loudest {:.3} {}", s.ch.len(), s.rate, s.seconds(s.len()), s.loudest(0..s.len()), note.unwrap_or_default()),
                Err(e) => println!("{f}: {e}"),
            }
        }
        return;
    }
    // Draws the program's icon anew, into this folder.
    if args.len() == 2 && args[0] == "--draw-icon" {
        shot::icon(&args[1]).unwrap();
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
        match eframe::run_native(NAME, options(r), Box::new(move |cc| Ok(Box::new(App::new(&cc.egui_ctx, s))))) {
            Ok(()) => return,
            Err(e) => eprintln!("{e}"),
        }
    }
    std::process::exit(1);
}
