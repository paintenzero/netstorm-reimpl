//! `nstool`: inspect and mod original NetStorm data.
//!
//! ```text
//! nstool [--game DIR] [--mod DIR]... list
//! nstool cat d/raincannon.type
//! nstool extract d/raincannon.type out.txt      # plain text, edit, drop into a mod dir
//! nstool types [KEY...]                          # table of type settings
//! nstool sheet raincannon out.png                # sprite sheet of one type
//! nstool export-all OUTDIR                       # every frame of every type as PNG
//! nstool mission totherescue
//! nstool movie movie/englishintro2x.smk OUTDIR 0 600   # frames as PNG, sound as WAV
//! ```

use std::path::{Path, PathBuf};

use ns_formats::{Frame, GameData, Palette};

fn usage() -> ! {
    eprintln!("usage: nstool [--game DIR] [--mod DIR]... <list|cat|extract|types|frames|sheet|export-all|mission|movie> ...");
    std::process::exit(2)
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut game: Option<PathBuf> = None;
    let mut mods: Vec<PathBuf> = Vec::new();
    while args.first().is_some_and(|a| a.starts_with("--")) {
        let flag = args.remove(0);
        let val = if args.is_empty() { usage() } else { args.remove(0) };
        match flag.as_str() {
            "--game" => game = Some(val.into()),
            "--mod" => mods.push(val.into()),
            _ => usage(),
        }
    }
    let Some(cmd) = args.first().cloned() else { usage() };
    let dir = game.or_else(ns_formats::find_game_dir).unwrap_or_else(|| {
        eprintln!("NetStorm data not found; pass --game DIR or set NETSTORM_DIR");
        std::process::exit(1)
    });
    let mod_refs: Vec<&Path> = mods.iter().map(PathBuf::as_path).collect();
    let data = GameData::load(&dir, &mod_refs).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    for p in &data.problems {
        eprintln!("warning: {p}");
    }
    let arg = |i: usize| args.get(i).cloned().unwrap_or_else(|| usage());
    match cmd.as_str() {
        "list" => {
            for p in data.vfs.list() {
                println!("{p}");
            }
        }
        "cat" => {
            let t = data.vfs.read_text(&arg(1)).unwrap_or_else(|| die("no such entry"));
            print!("{t}");
        }
        "extract" => {
            let b = data.vfs.read(&arg(1)).unwrap_or_else(|| die("no such entry"));
            std::fs::write(arg(2), b).unwrap_or_else(|e| die(&e.to_string()));
        }
        "types" => {
            let keys: Vec<String> = if args.len() > 1 {
                args[1..].to_vec()
            } else {
                ["class", "theme", "level", "cost", "maxHitPoints", "range", "hpPerSec", "speed", "foot_x", "foot_y", "techBit"]
                    .iter()
                    .map(|s| s.to_string())
                    .collect()
            };
            print!("{:<26}{:<6}{:<6}", "type", "lines", "bank");
            for k in &keys {
                print!("{:<14}", k);
            }
            println!("flags");
            for (name, u) in &data.types {
                print!("{:<26}{:<6}{:<6}", name, u.def.frames.len(), u.bank.map(|b| b.to_string()).unwrap_or("-".into()));
                for k in &keys {
                    let v = u.def.get(k).map(|v| match v {
                        ns_formats::Value::Int(i) => i.to_string(),
                        ns_formats::Value::Float(f) => format!("{f}"),
                        ns_formats::Value::Str(s) | ns_formats::Value::Ident(s) => s.clone(),
                    });
                    let mut s = v.unwrap_or_default();
                    s.truncate(13);
                    print!("{:<14}", s);
                }
                println!("{}", u.def.flags.join(" "));
            }
        }
        "sheet" => {
            let name = arg(1);
            let u = data.unit(&name).unwrap_or_else(|| die("no such type"));
            let bank = &data.shapes.banks[u.bank.unwrap_or_else(|| die("type has no sprites"))];
            let frames: Vec<&Frame> = bank.frames.iter().collect();
            write_sheet(&frames, &data.palette, Path::new(&arg(2)));
        }
        // Which palette a frame was drawn for: scores every palette on the
        // disc by how smooth the frame looks with it (lower is smoother).
        "palette-fit" => {
            let name = arg(1);
            let line: usize = arg(2).parse().unwrap_or_else(|_| usage());
            let u = data.unit(&name).unwrap_or_else(|| die("no such type"));
            let f = &data.shapes.banks[u.bank.unwrap_or_else(|| die("type has no sprites"))].frames[line];
            let mut cands: Vec<(String, ns_formats::Palette)> = vec![("<game>".into(), data.palette.clone())];
            for path in data.vfs.list() {
                let lower = path.to_ascii_lowercase();
                let Some(bytes) = data.vfs.read(&path) else { continue };
                let pal = if lower.ends_with(".gif") {
                    ns_formats::IndexedImage::decode_gif(&bytes).ok().map(|i| i.palette)
                } else if lower.ends_with(".col") {
                    ns_formats::Palette::from_col(&bytes).ok()
                } else {
                    None
                };
                if let Some(p) = pal {
                    cands.push((path, p));
                }
            }
            let (w, h) = (f.width as usize, f.height as usize);
            let mut scores: Vec<(f64, String)> = cands
                .iter()
                .map(|(n, p)| {
                    let (mut sum, mut cnt) = (0f64, 0f64);
                    for y in 0..h {
                        for x in 0..w {
                            let i = y * w + x;
                            for j in [if x + 1 < w { Some(i + 1) } else { None }, if y + 1 < h { Some(i + w) } else { None }].into_iter().flatten() {
                                if f.mask[i] && f.mask[j] {
                                    let (a, b) = (p.rgb(f.pixels[i]), p.rgb(f.pixels[j]));
                                    sum += (0..3).map(|k| (a[k] as f64 - b[k] as f64).abs()).sum::<f64>();
                                    cnt += 1.0;
                                }
                            }
                        }
                    }
                    (sum / cnt.max(1.0), n.clone())
                })
                .collect();
            scores.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            for (s, n) in scores.iter().take(12) {
                println!("{s:8.2}  {n}");
            }
            if let (Some(out), Some((_, best))) = (args.get(3), scores.first()) {
                let p = &cands.iter().find(|c| &c.0 == best).unwrap().1;
                write_png(Path::new(out), f.width, f.height, &f.to_rgba(p));
            }
        }
        "frames" => {
            let name = arg(1);
            let u = data.unit(&name).unwrap_or_else(|| die("no such type"));
            let bank = u.bank.map(|b| &data.shapes.banks[b]);
            println!("{} bank {:?}, default frame {}", u.def.name, u.bank, u.def.default_frame());
            for (i, f) in u.def.frames.iter().enumerate() {
                let size = bank
                    .and_then(|b| b.primary(i))
                    .map(|fr| {
                        let sh = bank.and_then(|b| b.secondary(i, u.def.frames.len())).map(|s| format!(" shadow {}x{} at ({},{})", s.width, s.height, s.x0, s.y0)).unwrap_or_default();
                        format!("{}x{} at ({},{}){sh}", fr.width, fr.height, fr.x0, fr.y0)
                    })
                    .unwrap_or_else(|| "-".into());
                println!("  {i:3} {:6} {:14} {}", f.label, size, f.flags.join(" "));
            }
        }
        "export-all" => {
            let out = PathBuf::from(arg(1));
            std::fs::create_dir_all(&out).unwrap();
            let mut n = 0;
            for bank in &data.shapes.banks {
                let d = out.join(&bank.type_name);
                std::fs::create_dir_all(&d).unwrap();
                for (i, f) in bank.frames.iter().enumerate() {
                    if !f.is_empty() {
                        write_png(&d.join(format!("{i:03}.png")), f.width, f.height, &f.to_rgba(&data.palette));
                        n += 1;
                    }
                }
            }
            println!("wrote {n} frames to {}", out.display());
        }
        "mission" => {
            let m = data.mission(&arg(1), "english").unwrap_or_else(|| die("no such mission"));
            println!("title: {:?}", m.title());
            for (k, v) in &m.header {
                println!("  {k} = {v}");
            }
            for ai in m.ai_players() {
                println!("{ai:?}");
            }
        }
        "movie" => {
            let bytes = std::fs::read(dir.join(arg(1))).or_else(|_| std::fs::read(arg(1))).unwrap_or_else(|e| die(&e.to_string()));
            let smk = ns_formats::Smacker::parse(bytes).unwrap_or_else(|e| die(&e.to_string()));
            let out = PathBuf::from(arg(2));
            std::fs::create_dir_all(&out).unwrap();
            println!("{}x{}, {} frames, {:.4} s each, sound {:?}", smk.width, smk.height, smk.frames, smk.frame_time, smk.audio[0]);
            let want: Vec<usize> = args[3..].iter().filter_map(|a| a.parse().ok()).collect();
            let mut dec = smk.frames();
            while dec.advance(&smk) {
                let i = dec.position() - 1;
                if want.contains(&i) {
                    write_png(&out.join(format!("frame{i:04}.png")), smk.width, smk.height, &dec.rgba());
                }
            }
            if let Some((fmt, samples)) = smk.audio(0) {
                let w = ns_formats::smacker::wav(fmt, &samples);
                std::fs::write(out.join("sound.wav"), w).unwrap();
                println!("sound: {} samples", samples.len());
            }
        }
        _ => usage(),
    }
}

fn die(m: &str) -> ! {
    eprintln!("{m}");
    std::process::exit(1)
}

fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) {
    let file = std::fs::File::create(path).unwrap_or_else(|e| die(&format!("{}: {e}", path.display())));
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(rgba).unwrap();
}

fn write_sheet(frames: &[&Frame], pal: &Palette, path: &Path) {
    let cell_w = frames.iter().map(|f| f.width).max().unwrap_or(1) + 2;
    let cell_h = frames.iter().map(|f| f.height).max().unwrap_or(1) + 2;
    let cols = (frames.len() as f64).sqrt().ceil().max(1.0) as u32;
    let rows = (frames.len() as u32).div_ceil(cols).max(1);
    let (w, h) = (cols * cell_w, rows * cell_h);
    let mut img = vec![0u8; (w * h * 4) as usize];
    for px in img.chunks_exact_mut(4) {
        px.copy_from_slice(&[40, 40, 60, 255]);
    }
    for (i, f) in frames.iter().enumerate() {
        let (ox, oy) = ((i as u32 % cols) * cell_w + 1, (i as u32 / cols) * cell_h + 1);
        for y in 0..f.height {
            for x in 0..f.width {
                if let Some(c) = f.get(x, y) {
                    let [r, g, b] = pal.rgb(c);
                    let o = (((oy + y) * w + ox + x) * 4) as usize;
                    img[o..o + 4].copy_from_slice(&[r, g, b, 255]);
                }
            }
        }
    }
    write_png(path, w, h, &img);
}
