//! vulu-sign — yayın dosyalarını ~/.config/vulu-release anahtarıyla imzalar.
//! Kullanım:
//!   vulu-sign sign <dosya> [--key <pem>]
//!   vulu-sign verify <dosya>
//!   vulu-sign feed --version V --notes-file F --asset <yol> --out <besleme.json>
use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use vulu_sign::{build_feed, default_key_path, load_key, sign_file};

const KULLANIM: &str = "kullanım:\n  vulu-sign sign <dosya> [--key <pem>]\n  vulu-sign verify <dosya>\n  vulu-sign feed --version V --notes-file F --asset <yol> --out <besleme.json>";

/// `--ad değer` çiftini argümanlardan çıkarır.
fn take_opt(args: &mut Vec<String>, name: &str) -> Result<Option<String>> {
    let Some(i) = args.iter().position(|a| a == name) else {
        return Ok(None);
    };
    if i + 1 >= args.len() {
        bail!("{name} için değer eksik");
    }
    let v = args.remove(i + 1);
    args.remove(i);
    Ok(Some(v))
}

fn required(args: &mut Vec<String>, name: &str) -> Result<String> {
    take_opt(args, name)?.with_context(|| format!("{name} gerekli"))
}

fn run() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        bail!("{KULLANIM}");
    }
    let cmd = args.remove(0);
    match cmd.as_str() {
        "sign" => {
            let key_path = take_opt(&mut args, "--key")?.map(PathBuf::from).unwrap_or_else(default_key_path);
            let [file] = args.as_slice() else { bail!("{KULLANIM}") };
            let key = load_key(&key_path)?;
            let sig = sign_file(&PathBuf::from(file), &key, None)?;
            println!("imzalandı ve doğrulandı: {}", sig.display());
        }
        "verify" => {
            let [file] = args.as_slice() else { bail!("{KULLANIM}") };
            let data = std::fs::read(file).with_context(|| format!("okunamadı: {file}"))?;
            let sig = std::fs::read_to_string(format!("{file}.sig")).with_context(|| format!("okunamadı: {file}.sig"))?;
            if !vulu_update::verify::verify(&data, &sig) {
                bail!("imza geçersiz: {file}");
            }
            println!("doğrulandı: {file}");
        }
        "feed" => {
            let version = required(&mut args, "--version")?;
            let notes_file = required(&mut args, "--notes-file")?;
            let asset = required(&mut args, "--asset")?;
            let out = required(&mut args, "--out")?;
            if !args.is_empty() {
                bail!("{KULLANIM}");
            }
            let notes = std::fs::read_to_string(&notes_file).with_context(|| format!("okunamadı: {notes_file}"))?;
            let feed = build_feed(&version, notes.trim_end(), &PathBuf::from(asset))?;
            std::fs::write(&out, serde_json::to_string_pretty(&feed)?).with_context(|| format!("yazılamadı: {out}"))?;
            println!("besleme yazıldı: {out}");
        }
        _ => bail!("{KULLANIM}"),
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("hata: {e}");
        std::process::exit(1);
    }
}
