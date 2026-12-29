//! `muunna report.md --to pdf`

use muunna_core::compress::{self, Compressed};
use muunna_core::{Error, Fidelity, Format, Job, Kind, Options, convert, default_output, merge, targets};
use rayon::prelude::*;
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

const HELP: &str = "Convert files from one format to another, offline.

Usage:
  muunna <file>... --to <format> [options]
  muunna <file>... --compress [options]
  muunna <file>... --merge -o <file>
  muunna formats [<extension>] [--jsonl]

Options:
  -t, --to <format>      Target format: pdf, docx, png, xlsx...
  -c, --compress         Make the files lighter without a visible loss, in the same format
  -m, --merge            Make one file of all of them, in the order given; the name after -o says
                         which kind: pdf, xlsx for tables, md or txt or csv for files of that kind
  -o, --output <path>    Output file, or folder when there are several inputs
  -q, --quality <1-100>  Quality of lossy pictures and videos (default 88)
      --dpi <number>     Resolution of pages turned into pictures (default 150)
  -j, --jobs <number>    Conversions run at the same time (default: all cores)
      --jsonl            Print one JSON line per input file or source format
  -h, --help             Show this help
  -V, --version          Show the version

Existing files are never replaced: the new one gets a number.";

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("muunna: {e}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<bool, String> {
    let mut args = std::env::args_os().skip(1);
    let (mut inputs, mut to, mut output, mut jobs) = (Vec::<PathBuf>::new(), None, None::<PathBuf>, 0usize);
    let mut options = Options::default();
    let (mut jsonl, mut lighter, mut together) = (false, false, false);
    while let Some(a) = args.next() {
        let mut value = |name: &str| args.next().ok_or(format!("{name} needs a value"));
        let text = |v: std::ffi::OsString| v.to_string_lossy().into_owned();
        match a.to_str() {
            Some("-h" | "--help") => {
                println!("{HELP}");
                return Ok(true);
            }
            Some("-V" | "--version") => {
                println!("muunna {}", env!("CARGO_PKG_VERSION"));
                return Ok(true);
            }
            Some("-t" | "--to") => {
                let v = text(value("--to")?);
                to = Some(Format::from_ext(&v).ok_or(format!("unknown format: {v}"))?);
            }
            Some("-c" | "--compress") => lighter = true,
            Some("-m" | "--merge") => together = true,
            Some("-o" | "--output") => output = Some(value("--output")?.into()),
            Some("-q" | "--quality") => {
                let v = text(value("--quality")?);
                options.quality = v.parse().ok().filter(|q| (1..=100).contains(q)).ok_or("quality goes from 1 to 100")?;
            }
            Some("--dpi") => {
                let v = text(value("--dpi")?);
                options.dpi = v.parse().ok().filter(|d| (10.0..=1200.0).contains(d)).ok_or("dpi goes from 10 to 1200")?;
            }
            Some("-j" | "--jobs") => jobs = text(value("--jobs")?).parse().map_err(|_| "--jobs needs a number")?,
            Some("--jsonl") => jsonl = true,
            Some("--") => inputs.extend(args.by_ref().map(PathBuf::from)),
            Some(s) if s.starts_with('-') && s.len() > 1 => return Err(format!("unknown option {s} (see --help)")),
            _ => inputs.push(a.into()),
        }
    }
    if inputs.first().is_some_and(|i| i.as_os_str() == "formats") && to.is_none() {
        if jsonl && inputs.len() > 2 {
            return Err("formats accepts at most one extension".into());
        }
        return formats(inputs.get(1), jsonl);
    }
    if inputs.is_empty() {
        return Err(format!("no file given\n\n{HELP}"));
    }
    if jsonl && (lighter || together) {
        return Err("--jsonl goes with --to or formats".into());
    }
    rayon::ThreadPoolBuilder::new().num_threads(jobs).build_global().map_err(|e| e.to_string())?;
    if together {
        let out = output.ok_or("where to? add -o whole.pdf, for example")?;
        let to = to.or_else(|| Format::from_name(&out)).ok_or("the name after -o needs an extension, .pdf for example")?;
        let start = Instant::now();
        return Ok(match merge::merge(&inputs, to, &out, &AtomicBool::new(false), &|_| {}) {
            Ok(file) => {
                println!("{} files -> {} ({:.0?})", inputs.len(), file.display(), start.elapsed());
                true
            }
            Err(e) => {
                eprintln!("{e}");
                false
            }
        });
    }
    if lighter {
        if to.is_some() {
            return Err("--compress keeps the format: leave out --to".into());
        }
        return Ok(make_lighter(&inputs, output.as_deref()));
    }
    let to = to.ok_or("which format? add --to pdf, for example")?;
    if jsonl && inputs.iter().chain(&output).any(|p| p.to_str().is_none()) {
        return Err("--jsonl requires UTF-8 paths".into());
    }

    let several = inputs.len() > 1;
    let cancel = AtomicBool::new(false);
    let ok = AtomicBool::new(true);
    inputs.par_iter().enumerate().try_for_each(|(index, input)| {
        let start = Instant::now();
        let out = match &output {
            Some(o) if several || o.is_dir() => default_output(input, to, Some(o)),
            Some(o) => o.clone(),
            None => default_output(input, to, None),
        };
        let job = Job { input: input.clone(), output: out, to, options };
        match convert(&job, &cancel) {
            Ok(r) if jsonl => {
                let mut record = json!({
                    "version": 1, "index": index, "input": input, "status": "ok", "files": r.files
                });
                if !r.lost.is_empty() {
                    record["lost"] = json!({"charts": r.lost.charts, "equations": r.lost.equations, "scan": r.lost.scan});
                }
                emit(record)?;
            }
            Ok(r) => {
                let more = if r.files.len() > 1 { format!(" and {} more", r.files.len() - 1) } else { String::new() };
                println!("{} -> {}{more} ({:.0?})", input.display(), r.files[0].display(), start.elapsed());
                if !r.lost.is_empty() {
                    eprintln!("{}: {}", input.display(), r.lost);
                }
            }
            Err(e) => {
                ok.store(false, Ordering::Relaxed);
                if jsonl {
                    emit(json!({
                        "version": 1, "index": index, "input": input, "status": "error",
                        "error": { "code": error_code(&e) }, "partial_outputs_possible": true
                    }))?;
                } else {
                    eprintln!("{}: {e}", input.display());
                }
            }
        }
        Ok::<_, String>(())
    })?;
    Ok(ok.into_inner())
}

fn emit(record: serde_json::Value) -> Result<(), String> {
    writeln!(std::io::stdout().lock(), "{record}").map_err(|e| e.to_string())
}

fn error_code(error: &Error) -> &'static str {
    match error {
        Error::Io(_) => "io",
        Error::Unsupported { .. } => "unsupported",
        Error::UnknownFormat => "unknown_format",
        Error::Invalid(_) => "invalid_input",
        Error::Encrypted => "encrypted",
        Error::Signed => "signed",
        Error::NoText => "no_text",
        Error::NoTable => "no_table",
        Error::MissingTool(_) => "missing_tool",
        Error::Cancelled => "cancelled",
        Error::InFile { source, .. } => error_code(source),
        Error::Other(_) => "other",
    }
}

fn make_lighter(inputs: &[PathBuf], output: Option<&Path>) -> bool {
    let cancel = AtomicBool::new(false);
    let ok = AtomicBool::new(true);
    let one = |input: &PathBuf| {
        let start = Instant::now();
        let from = Format::detect(input);
        let beside = |dir| from.map(|f| compress::output(input, f, " - compressed", dir));
        let out = match output {
            Some(o) if inputs.len() > 1 || o.is_dir() => beside(Some(o)),
            Some(o) => Some(o.to_path_buf()),
            None => beside(None),
        };
        let made = match (from.filter(|f| compress::offered(*f)), out) {
            (Some(_), Some(out)) => compress::compress(input, &out, &cancel).map_err(|e| e.to_string()),
            _ => Err("this type of file cannot be compressed here".into()),
        };
        match made {
            Ok(Compressed::Lighter { file, before, after }) => {
                println!("{} -> {}: {before} -> {after} bytes, {}% ({:.0?})", input.display(), file.display(), after * 100 / before.max(1), start.elapsed());
            }
            Ok(Compressed::Already) => println!("{}: already well compressed", input.display()),
            Err(e) => {
                ok.store(false, Ordering::Relaxed);
                eprintln!("{}: {e}", input.display());
            }
        }
    };
    // A video keeps the whole processor busy by itself.
    let (videos, others): (Vec<_>, Vec<_>) = inputs.iter().partition(|i| Format::from_name(i).is_some_and(|f| f.kind() == Kind::Video));
    others.par_iter().for_each(|i| one(i));
    videos.iter().for_each(|i| one(i));
    ok.into_inner()
}

fn formats(ext: Option<&PathBuf>, jsonl: bool) -> Result<bool, String> {
    let show = |f: Format| {
        if jsonl {
            let list: Vec<_> = targets(f).into_iter().map(|(t, q)| {
                let fidelity = match q {
                    Fidelity::Faithful => "faithful",
                    Fidelity::Rebuilt => "rebuilt",
                    Fidelity::Approximate => "approximate",
                };
                json!({"format": t.ext(), "fidelity": fidelity})
            }).collect();
            let mut record = json!({"version": 1, "source": f.ext()});
            record["targets"] = serde_json::Value::Array(list);
            return emit(record);
        }
        let t: Vec<String> = targets(f)
            .into_iter()
            .map(|(t, q)| format!("{}{}", t.ext(), if q == Fidelity::Approximate { "~" } else { "" }))
            .collect();
        if !t.is_empty() {
            println!("{:<8} {}", f.ext(), t.join(" "));
        }
        Ok(())
    };
    if let Some(e) = ext {
        let e = e.to_string_lossy();
        show(Format::from_ext(&e).ok_or(format!("unknown format: {e}"))?)?;
        return Ok(true);
    }
    for k in [Kind::Document, Kind::Sheet, Kind::Data, Kind::Image, Kind::Archive, Kind::Audio, Kind::Video] {
        Format::ALL.iter().copied().filter(|f| f.kind() == k).try_for_each(show)?;
    }
    if !jsonl {
        println!("\n~ approximate: the layout is rebuilt from what is on the page, check the result.");
    }
    Ok(true)
}
