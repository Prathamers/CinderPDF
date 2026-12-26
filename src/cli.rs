// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (c) 2026 Prathamers / CinderPDF Contributors
// This file is part of CinderPDF (Open Core): https://github.com/Prathamers/CinderPDF

//! Scriptable power-user CLI with Swiss-style monospace output.

use std::fs;
use std::io::IsTerminal;
use std::path::Path;

use crate::ops::{annotations, backends, diff, inspect, pages, security, OutlineItem, RedactBox};
use crate::pdf::builder;
use crate::server::{self, DEFAULT_PORT, VERSION};
use crate::util::{human_bytes, parse_hex_color, AppError, AppResult};

const DEFAULT_PII_KINDS: &[&str] = &[
    "email", "phone", "ssn", "card", "ipv4", "apikey", "jwt", "iban", "date",
];

struct Theme {
    acc: &'static str,
    dim: &'static str,
    ok: &'static str,
    err: &'static str,
    rst: &'static str,
}

impl Theme {
    fn stdout() -> Self {
        Self::new(std::io::stdout().is_terminal())
    }
    fn stderr() -> Self {
        Self::new(std::io::stderr().is_terminal())
    }
    fn new(tty: bool) -> Self {
        if tty {
            Self {
                acc: "\x1b[38;5;166m",
                dim: "\x1b[2m",
                ok: "\x1b[38;5;71m",
                err: "\x1b[38;5;160m",
                rst: "\x1b[0m",
            }
        } else {
            Self {
                acc: "",
                dim: "",
                ok: "",
                err: "",
                rst: "",
            }
        }
    }
}

pub fn print_error(err: &AppError) {
    let t = Theme::stderr();
    eprintln!("{}error:{} {}", t.err, t.rst, err);
}

pub fn dispatch(args: &[String]) -> AppResult<()> {
    if args.is_empty() {
        return server::run_server(DEFAULT_PORT, true, None, false);
    }

    let first = args[0].as_str();
    match first {
        "help" | "--help" | "-h" => {
            print_help();
            Ok(())
        }
        "--version" | "-V" | "version" => {
            println!("rusty-pdf {VERSION}");
            Ok(())
        }
        "serve" => cmd_serve(&args[1..]),
        "demo" => cmd_demo(&args[1..]),
        "inspect" => cmd_inspect(&args[1..]),
        "diff" => cmd_diff(&args[1..]),
        "redact" => cmd_redact(&args[1..]),
        "scrub" => cmd_scrub(&args[1..]),
        "merge" => cmd_merge(&args[1..]),
        "split" => cmd_split(&args[1..]),
        "compress" => cmd_compress(&args[1..]),
        "extract" => cmd_extract(&args[1..]),
        "outline" => cmd_outline(&args[1..]),
        "bates" => cmd_bates(&args[1..]),
        "watermark" => cmd_watermark(&args[1..]),
        "booklet" => cmd_booklet(&args[1..]),
        "nup" => cmd_nup(&args[1..]),
        "crop" => cmd_crop(&args[1..]),
        "linearize" => cmd_linearize(&args[1..]),
        "ocr" => cmd_ocr(&args[1..]),
        other if other.to_ascii_lowercase().ends_with(".pdf") || Path::new(other).is_file() => {
            // Direct launch: `rusty-pdf doc.pdf [--app] [--port N]`
            let (port, explicit_port, launch_app) = parse_serve_flags(&args[1..])?;
            server::run_server(port, !explicit_port, Some(other), launch_app)
        }
        other => Err(AppError::invalid(format!(
            "unknown command '{other}' (run `rusty-pdf help`)"
        ))),
    }
}

fn print_help() {
    let t = Theme::stdout();
    println!(
        "{acc}codename:rusty pdf{rst} {dim}v{VERSION}{rst} — pure-Rust PDF editor & forensic studio

{acc}USAGE{rst}
  rusty-pdf                          Launch studio on 127.0.0.1:7331
  rusty-pdf <file.pdf> [--app]       Open PDF directly in studio
  rusty-pdf <command> [options]

{acc}COMMANDS{rst}
  serve [file] [--port N] [--app]    Start local HTTP studio server
  demo -o <out>                      Generate 6-page showcase PDF
  inspect <file> [--objects] [--fonts] [--xref]
  diff <a> <b> [--format text|json]  Compare two PDFs
  redact <file> [--pattern P] [--kinds email,ssn,card] -o <out> [--no-burn]
  scrub <file> -o <out>              Strip metadata, XMP, actions, embedded files
  merge <out> <in1> <in2>... [--interleave | --interleave-rev]
  split <file> --pages <spec> -o <out>
  compress <file> [--preset lossless|screen|ebook|printer] -o <out>
  extract <file> --mode text|tables|images|links|attachments|json
  outline <file> [--auto] [--save]   Inspect or build PDF bookmarks
  bates <file> --prefix P [--start 1] [--digits 5] -o <out>
  watermark <file> --text T [--tiled] -o <out>
  booklet <file> -o <out>            Saddle-stitch imposition
  nup <file> --grid 2x2 -o <out>     Multi-up layout (2x1|2x2|3x3)
  crop <file> -o <out>               Auto-crop whitespace margins
  linearize <file> -o <out>          Fast web view linearization
  help | --version",
        acc = t.acc,
        dim = t.dim,
        rst = t.rst,
    );
}

fn next_val<'a>(args: &'a [String], i: &mut usize, flag: &str) -> AppResult<&'a str> {
    *i += 1;
    args.get(*i)
        .map(|s| s.as_str())
        .ok_or_else(|| AppError::invalid(format!("missing value for {flag}")))
}

fn read_pdf(path: &str) -> AppResult<Vec<u8>> {
    fs::read(path).map_err(|e| AppError::io(format!("failed reading '{path}': {e}")))
}

fn write_pdf(path: &str, bytes: &[u8]) -> AppResult<()> {
    fs::write(path, bytes).map_err(|e| AppError::io(format!("failed writing '{path}': {e}")))
}

fn parse_serve_flags(args: &[String]) -> AppResult<(u16, bool, bool)> {
    let mut port = DEFAULT_PORT;
    let mut explicit_port = false;
    let mut launch_app = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--port" | "-p" => {
                let val = next_val(args, &mut i, "--port")?;
                port = val
                    .parse::<u16>()
                    .map_err(|_| AppError::invalid(format!("invalid port '{val}'")))?;
                explicit_port = true;
            }
            "--app" => launch_app = true,
            other => {
                return Err(AppError::invalid(format!(
                    "unexpected flag '{other}' for serve"
                )));
            }
        }
        i += 1;
    }
    Ok((port, explicit_port, launch_app))
}

fn cmd_serve(args: &[String]) -> AppResult<()> {
    let mut file: Option<&str> = None;
    let mut port = DEFAULT_PORT;
    let mut explicit_port = false;
    let mut launch_app = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--port" | "-p" => {
                let val = next_val(args, &mut i, "--port")?;
                port = val
                    .parse::<u16>()
                    .map_err(|_| AppError::invalid(format!("invalid port '{val}'")))?;
                explicit_port = true;
            }
            "--app" => launch_app = true,
            s if s.starts_with('-') => {
                return Err(AppError::invalid(format!("unknown flag '{s}' for serve")));
            }
            s => {
                if file.is_some() {
                    return Err(AppError::invalid("serve accepts at most one file path"));
                }
                file = Some(s);
            }
        }
        i += 1;
    }
    server::run_server(port, !explicit_port, file, launch_app)
}

fn cmd_demo(args: &[String]) -> AppResult<()> {
    let mut out: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => out = Some(next_val(args, &mut i, "-o")?),
            other => return Err(AppError::invalid(format!("unexpected arg '{other}'"))),
        }
        i += 1;
    }
    let out_path = out.ok_or_else(|| AppError::invalid("demo requires -o <out>"))?;
    let bytes = builder::build_demo_pdf();
    write_pdf(out_path, &bytes)?;
    let t = Theme::stdout();
    println!(
        "{}wrote{} {}  {}",
        t.acc,
        t.rst,
        out_path,
        human_bytes(bytes.len() as u64)
    );
    Ok(())
}

fn cmd_inspect(args: &[String]) -> AppResult<()> {
    let mut file: Option<&str> = None;
    let mut show_objects = false;
    let mut show_fonts = false;
    let mut show_xref = false;
    for a in args {
        match a.as_str() {
            "--objects" => show_objects = true,
            "--fonts" => show_fonts = true,
            "--xref" => show_xref = true,
            s if s.starts_with('-') => {
                return Err(AppError::invalid(format!("unknown flag '{s}'")));
            }
            s => file = Some(s),
        }
    }
    let path = file.ok_or_else(|| AppError::invalid("inspect requires <file>"))?;
    let bytes = read_pdf(path)?;
    let name = Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(path);
    let summary = inspect::doc_summary(&bytes, name, Some(path), false)?;
    let t = Theme::stdout();

    println!("{}inspect{}  {}", t.acc, t.rst, name);
    println!("  size       {} ({} bytes)", summary.get_str("sizeHuman").unwrap_or("-"), bytes.len());
    println!("  pages      {}", summary.get_usize("pageCount").unwrap_or(0));
    println!("  version    PDF {}", summary.get_str("pdfVersion").unwrap_or("?"));
    println!("  sha256     {}", summary.get_str("shortHash").unwrap_or("-"));
    println!(
        "  flags      encrypted={}  linearized={}",
        summary.get_bool("encrypted").unwrap_or(false),
        summary.get_bool("linearized").unwrap_or(false)
    );
    println!(
        "  security   risk {} ({})",
        summary.get_i64("riskScore").unwrap_or(0),
        summary.get_str("riskLevel").unwrap_or("unknown")
    );
    println!(
        "  contents   outline={}  forms={}  fonts={}  annots={}  attachments={}",
        summary.get_usize("outlineCount").unwrap_or(0),
        summary.get_usize("formFieldCount").unwrap_or(0),
        summary.get_usize("fontCount").unwrap_or(0),
        summary.get_usize("annotationCount").unwrap_or(0),
        summary.get_usize("attachmentCount").unwrap_or(0),
    );
    for (label, key) in [
        ("title", "title"),
        ("author", "author"),
        ("creator", "creator"),
        ("producer", "producer"),
    ] {
        if let Some(v) = summary.get_str(key).filter(|s| !s.is_empty()) {
            println!("  {label:<10} {v}");
        }
    }

    if show_fonts {
        let fonts = inspect::extract_fonts(&bytes)?;
        println!("\n{}fonts{}", t.acc, t.rst);
        if let Some(arr) = fonts.get_arr("fonts") {
            if arr.is_empty() {
                println!("  (none)");
            } else {
                println!("  {:<32} {:<12} {:<14} {}", "name", "type", "encoding", "embedded");
                for f in arr {
                    println!(
                        "  {:<32} {:<12} {:<14} {}",
                        truncate(f.get_str("name").unwrap_or("-"), 32),
                        f.get_str("type").unwrap_or("-"),
                        truncate(f.get_str("encoding").unwrap_or("-"), 14),
                        f.get_bool("embedded").unwrap_or(false),
                    );
                }
            }
        }
    }

    if show_xref {
        let objs = inspect::xray_objects(&bytes, 1, "")?;
        let xray = inspect::size_xray(&bytes)?;
        println!("\n{}xref{}", t.acc, t.rst);
        println!("  header     {}", objs.get_str("header").unwrap_or("-"));
        println!("  xrefKind   {}", objs.get_str("xrefKind").unwrap_or("-"));
        println!("  objects    {}", objs.get_usize("totalObjects").unwrap_or(0));
        if let Some(segs) = xray.get_arr("segments") {
            for s in segs {
                println!(
                    "  {:<18} {:>9}  {:>5.1}%",
                    s.get_str("label").unwrap_or("-"),
                    human_bytes(s.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0)),
                    s.get_f64("pct").unwrap_or(0.0),
                );
            }
        }
    }

    if show_objects {
        let objs = inspect::xray_objects(&bytes, 200, "")?;
        println!(
            "\n{}objects{} ({} total)",
            t.acc,
            t.rst,
            objs.get_usize("totalObjects").unwrap_or(0)
        );
        if let Some(arr) = objs.get_arr("objects") {
            println!("  {:>5} {:<14} {:>8}  {}", "id", "type", "size", "preview");
            for o in arr {
                let kind = o
                    .get_str("subtype")
                    .filter(|s| !s.is_empty())
                    .or_else(|| o.get_str("objType"))
                    .unwrap_or("-");
                println!(
                    "  {:>5} {:<14} {:>8}  {}",
                    o.get_usize("id").unwrap_or(0),
                    truncate(kind, 14),
                    o.get_usize("size").unwrap_or(0),
                    truncate(o.get_str("preview").unwrap_or(""), 56),
                );
            }
        }
    }

    Ok(())
}

fn cmd_diff(args: &[String]) -> AppResult<()> {
    let mut positionals = Vec::new();
    let mut format = "text";
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--format" | "-f" => format = next_val(args, &mut i, "--format")?,
            s if s.starts_with('-') => return Err(AppError::invalid(format!("unknown flag '{s}'"))),
            s => positionals.push(s),
        }
        i += 1;
    }
    if positionals.len() != 2 {
        return Err(AppError::invalid("diff requires <a> <b>"));
    }
    let a_bytes = read_pdf(positionals[0])?;
    let b_bytes = read_pdf(positionals[1])?;
    let res = diff::diff_pdfs(&a_bytes, positionals[0], &b_bytes, positionals[1])?;
    if format == "json" {
        println!("{}", res.to_pretty_string());
        return Ok(());
    }
    if format != "text" {
        return Err(AppError::invalid("diff --format must be 'text' or 'json'"));
    }

    let t = Theme::stdout();
    println!("{}diff{}  {} → {}", t.acc, t.rst, positionals[0], positionals[1]);
    if let Some(s) = res.get("summary") {
        println!(
            "  pages      changed={}  added={}  removed={}",
            s.get_usize("changedPages").unwrap_or(0),
            s.get_usize("addedPages").unwrap_or(0),
            s.get_usize("removedPages").unwrap_or(0),
        );
        println!(
            "  words      +{} / -{}",
            s.get_usize("totalAddedWords").unwrap_or(0),
            s.get_usize("totalRemovedWords").unwrap_or(0),
        );
    }
    if let Some(meta) = res.get_arr("metadataDiff") {
        if !meta.is_empty() {
            println!("\n  {}metadata{}", t.dim, t.rst);
            for m in meta {
                println!(
                    "    {}: {:?} → {:?}",
                    m.get_str("key").unwrap_or("-"),
                    m.get_str("left").unwrap_or(""),
                    m.get_str("right").unwrap_or(""),
                );
            }
        }
    }
    if let Some(pdiffs) = res.get_arr("pageDiffs") {
        for pd in pdiffs {
            let status = pd.get_str("status").unwrap_or("same");
            if status == "same" {
                continue;
            }
            println!(
                "\n  {}page {}{} [{}]  +{} -{} ({:.1}%)",
                t.acc,
                pd.get_usize("page").unwrap_or(0),
                t.rst,
                status,
                pd.get_usize("addedWords").unwrap_or(0),
                pd.get_usize("removedWords").unwrap_or(0),
                pd.get_f64("changePct").unwrap_or(0.0),
            );
            if let Some(hunks) = pd.get_arr("hunks") {
                for h in hunks {
                    let tag = h.get_str("tag").unwrap_or("eq");
                    let txt = h.get_str("text").unwrap_or("");
                    match tag {
                        "add" => println!("    {}+ {}{}", t.ok, txt, t.rst),
                        "del" => println!("    {}- {}{}", t.err, txt, t.rst),
                        _ => println!("      {}{}{}", t.dim, truncate(txt, 76), t.rst),
                    }
                }
            }
        }
    }
    Ok(())
}

fn cmd_redact(args: &[String]) -> AppResult<()> {
    let mut file: Option<&str> = None;
    let mut out: Option<&str> = None;
    let mut pattern: Option<&str> = None;
    let mut kinds_arg: Option<&str> = None;
    let mut page_arg: Option<usize> = None;
    let mut rect_arg: Option<&str> = None;
    let mut verify = false;
    let mut top_left = false;
    let mut label: Option<String> = None;
    let mut extra_targets: Vec<String> = Vec::new();
    let mut burn_in = true;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-i" | "--input" => file = Some(next_val(args, &mut i, "--input")?),
            "-o" | "--output" => out = Some(next_val(args, &mut i, "--output")?),
            "--page" => {
                let raw = next_val(args, &mut i, "--page")?;
                page_arg = Some(
                    raw.parse::<usize>()
                        .map_err(|_| AppError::invalid("--page must be a positive integer"))?,
                );
            }
            "--rect" => rect_arg = Some(next_val(args, &mut i, "--rect")?),
            "--verify" => verify = true,
            "--top-left" => top_left = true,
            "--label" => label = Some(next_val(args, &mut i, "--label")?.to_string()),
            "--target" => extra_targets.push(next_val(args, &mut i, "--target")?.to_string()),
            "--pattern" => pattern = Some(next_val(args, &mut i, "--pattern")?),
            "--kinds" => kinds_arg = Some(next_val(args, &mut i, "--kinds")?),
            "--no-burn" => burn_in = false,
            s if s.starts_with('-') => return Err(AppError::invalid(format!("unknown flag '{s}'"))),
            s => file = Some(s),
        }
        i += 1;
    }
    let path = file.ok_or_else(|| AppError::invalid("redact requires --input <file> or <file>"))?;
    let out_path = out.ok_or_else(|| AppError::invalid("redact requires --output <out> or -o <out>"))?;
    let bytes = read_pdf(path)?;

    // Structural redaction mode: `redact --input in.pdf --output out.pdf --page N --rect x,y,w,h [--verify]`
    if let Some(rect_spec) = rect_arg {
        let page = page_arg.unwrap_or(1);
        let rect = crate::pdf::redact::RedactRect::parse(rect_spec)?;
        let opts = crate::pdf::redact::RedactOptions {
            top_left_origin: top_left,
            label,
            strip_metadata: true,
            ..Default::default()
        };
        let res = if verify {
            crate::pdf::redact::redact_region_verified(&bytes, page, rect, &opts, &extra_targets)?
        } else {
            crate::pdf::redact::redact_region(&bytes, page, rect, &opts)?
        };
        write_pdf(out_path, &res.bytes)?;
        let t = Theme::stdout();
        println!(
            "{}structural-redact{} page={page} rect=({:.1},{:.1},{:.1},{:.1}) → {} ({})",
            t.acc,
            t.rst,
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            out_path,
            human_bytes(res.bytes.len() as u64),
        );
        println!(
            "  {}stripped{}   text_ops={}  graphics_ops={}  image_ops={}  annots={}  fields={}  meta={}  gc_objs={}",
            t.dim,
            t.rst,
            res.stats.stripped_text_ops,
            res.stats.stripped_graphics_ops,
            res.stats.stripped_image_ops,
            res.stats.stripped_annots,
            res.stats.stripped_fields,
            res.stats.stripped_metadata,
            res.stats.gc_removed_objects,
        );
        if let Some(ref v) = res.verification {
            let color = if v.passed { t.ok } else { t.err };
            println!("  {}verify{}     {}{}{}", t.dim, t.rst, color, v.summary, t.rst);
            if !v.passed {
                return Err(AppError::conflict(v.summary.clone()));
            }
        }
        return Ok(());
    }

    let mut kinds: Vec<String> = Vec::new();
    let mut custom: Option<&str> = None;
    if let Some(k) = kinds_arg {
        kinds = k
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect();
    }
    if let Some(pat) = pattern {
        if DEFAULT_PII_KINDS.contains(&pat) && kinds.is_empty() {
            kinds.push(pat.to_string());
        } else {
            custom = Some(pat);
        }
    }
    if kinds.is_empty() && custom.is_none() {
        kinds = DEFAULT_PII_KINDS.iter().map(|s| (*s).to_string()).collect();
    }

    let scan = security::pii_scan(&bytes, &kinds, custom)?;
    let mut boxes = Vec::new();
    if let Some(matches) = scan.get_arr("matches") {
        for m in matches {
            boxes.push(RedactBox {
                page: m.get_usize("page").unwrap_or(1).max(1),
                x: m.get_f64("x").unwrap_or(0.0),
                y: m.get_f64("y").unwrap_or(0.0),
                w: m.get_f64("w").unwrap_or(0.0),
                h: m.get_f64("h").unwrap_or(0.0),
                label: "REDACTED".to_string(),
            });
        }
    }
    let (redacted, count, burned) =
        security::redact(&bytes, &boxes, burn_in, 180, (0.0, 0.0, 0.0), (1.0, 1.0, 1.0))?;
    write_pdf(out_path, &redacted)?;
    let t = Theme::stdout();
    println!(
        "{}redacted{} {} region(s) [burn={}] → {} ({})",
        t.acc,
        t.rst,
        count,
        burned,
        out_path,
        human_bytes(redacted.len() as u64)
    );
    Ok(())
}

fn cmd_scrub(args: &[String]) -> AppResult<()> {
    let mut file: Option<&str> = None;
    let mut out: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => out = Some(next_val(args, &mut i, "-o")?),
            s if s.starts_with('-') => return Err(AppError::invalid(format!("unknown flag '{s}'"))),
            s => file = Some(s),
        }
        i += 1;
    }
    let path = file.ok_or_else(|| AppError::invalid("scrub requires <file>"))?;
    let out_path = out.ok_or_else(|| AppError::invalid("scrub requires -o <out>"))?;
    let bytes = read_pdf(path)?;
    let (clean, removed, before, after) =
        security::scrub(&bytes, true, true, true, true, false, true)?;
    write_pdf(out_path, &clean)?;
    let t = Theme::stdout();
    println!(
        "{}scrubbed{} risk {before} → {after}  → {} ({})",
        t.acc,
        t.rst,
        out_path,
        human_bytes(clean.len() as u64)
    );
    for item in removed {
        println!("  - {item}");
    }
    Ok(())
}

fn cmd_merge(args: &[String]) -> AppResult<()> {
    let mut position = "end";
    let mut files = Vec::new();
    for a in args {
        match a.as_str() {
            "--interleave" => position = "interleave",
            "--interleave-rev" => position = "interleave_rev",
            s if s.starts_with('-') => return Err(AppError::invalid(format!("unknown flag '{s}'"))),
            s => files.push(s),
        }
    }
    if files.len() < 3 {
        return Err(AppError::invalid(
            "merge requires <out> <in1> <in2>...",
        ));
    }
    let out_path = files[0];
    let mut acc = read_pdf(files[1])?;
    for next in &files[2..] {
        let other = read_pdf(next)?;
        acc = pages::merge(&acc, &other, position)?;
    }
    write_pdf(out_path, &acc)?;
    let t = Theme::stdout();
    println!(
        "{}merged{} {} files ({position}) → {} ({})",
        t.acc,
        t.rst,
        files.len() - 1,
        out_path,
        human_bytes(acc.len() as u64)
    );
    Ok(())
}

fn cmd_split(args: &[String]) -> AppResult<()> {
    let mut file: Option<&str> = None;
    let mut spec: Option<&str> = None;
    let mut out: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--pages" => spec = Some(next_val(args, &mut i, "--pages")?),
            "-o" | "--output" => out = Some(next_val(args, &mut i, "-o")?),
            s if s.starts_with('-') => return Err(AppError::invalid(format!("unknown flag '{s}'"))),
            s => file = Some(s),
        }
        i += 1;
    }
    let path = file.ok_or_else(|| AppError::invalid("split requires <file>"))?;
    let page_spec = spec.ok_or_else(|| AppError::invalid("split requires --pages <spec>"))?;
    let out_path = out.ok_or_else(|| AppError::invalid("split requires -o <out>"))?;
    let bytes = read_pdf(path)?;
    let (extracted, count) = pages::extract(&bytes, page_spec)?;
    write_pdf(out_path, &extracted)?;
    let t = Theme::stdout();
    println!(
        "{}split{} {count} page(s) [{page_spec}] → {} ({})",
        t.acc,
        t.rst,
        out_path,
        human_bytes(extracted.len() as u64)
    );
    Ok(())
}

fn cmd_ocr(args: &[String]) -> AppResult<()> {
    let mut file: Option<&str> = None;
    let mut out: Option<&str> = None;
    let mut page_spec = "all";
    let mut lang = "eng";
    let mut dpi = 200u32;
    let mut mode = "searchable";
    let mut engine = "auto";
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-i" | "--input" => file = Some(next_val(args, &mut i, "--input")?),
            "-o" | "--output" => out = Some(next_val(args, &mut i, "--output")?),
            "--pages" => page_spec = next_val(args, &mut i, "--pages")?,
            "--lang" => lang = next_val(args, &mut i, "--lang")?,
            "--dpi" => {
                dpi = next_val(args, &mut i, "--dpi")?
                    .parse::<u32>()
                    .map_err(|_| AppError::invalid("--dpi must be a number"))?;
            }
            "--mode" => mode = next_val(args, &mut i, "--mode")?,
            "--engine" => engine = next_val(args, &mut i, "--engine")?,
            s if s.starts_with('-') => return Err(AppError::invalid(format!("unknown flag '{s}'"))),
            s => file = Some(s),
        }
        i += 1;
    }
    let path = file.ok_or_else(|| AppError::invalid("ocr requires <file>"))?;
    let bytes = read_pdf(path)?;
    let opts = crate::ops::ocr::OcrOptions {
        page_spec: page_spec.to_string(),
        lang: lang.to_string(),
        dpi,
        psm: 3,
        mode: mode.to_string(),
        engine: engine.to_string(),
    };
    let res = crate::ops::ocr::ocr_pdf(&bytes, &opts)?;
    let t = Theme::stdout();
    if mode == "json" {
        let mut obj = crate::json_obj! { "ok" => crate::util::Json::b(true) };
        for (k, v) in res.to_extra_fields() {
            obj.insert(k, v);
        }
        println!("{}", obj.to_pretty_string());
        return Ok(());
    }
    if let (Some(out_path), Some(pdf_out)) = (out, res.bytes.as_ref()) {
        write_pdf(out_path, pdf_out)?;
        println!(
            "{}ocr{} [{}] {} page(s), {} word(s) ({:.1}% conf) in {:.1} ms → {} ({})",
            t.acc,
            t.rst,
            res.engine,
            res.pages_processed,
            res.words_found,
            res.avg_confidence,
            res.elapsed_ms,
            out_path,
            human_bytes(pdf_out.len() as u64)
        );
    } else {
        println!(
            "{}ocr{} [{}] {} page(s), {} word(s) ({:.1}% conf) in {:.1} ms",
            t.acc, t.rst, res.engine, res.pages_processed, res.words_found, res.avg_confidence, res.elapsed_ms
        );
        for (p, txt) in &res.text_by_page {
            println!("\n--- page {p} ---\n{txt}");
        }
    }
    Ok(())
}

fn cmd_compress(args: &[String]) -> AppResult<()> {
    let mut file: Option<&str> = None;
    let mut out: Option<&str> = None;
    let mut preset = "turbo";
    let mut dedupe = true;
    let mut strip_meta = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--preset" => preset = next_val(args, &mut i, "--preset")?,
            "--dedupe" => dedupe = true,
            "--no-dedupe" => dedupe = false,
            "--strip-meta" => strip_meta = true,
            "-o" | "--output" => out = Some(next_val(args, &mut i, "-o")?),
            s if s.starts_with('-') => return Err(AppError::invalid(format!("unknown flag '{s}'"))),
            s => file = Some(s),
        }
        i += 1;
    }
    let path = file.ok_or_else(|| AppError::invalid("compress requires <file>"))?;
    let out_path = out.ok_or_else(|| AppError::invalid("compress requires -o <out>"))?;
    let bytes = read_pdf(path)?;
    let report = crate::ops::compress::compress_with_report(&bytes, preset, dedupe, strip_meta)?;
    write_pdf(out_path, &report.bytes)?;
    let t = Theme::stdout();
    let sign = if report.saved_pct >= 0.0 { "-" } else { "+" };
    println!(
        "{}compressed{} [{}] {} → {} ({}{:.1}%) in {:.1} ms ({:.1} MB/s) → {out_path}",
        t.acc,
        t.rst,
        report.engine,
        human_bytes(report.before_bytes as u64),
        human_bytes(report.after_bytes as u64),
        sign,
        report.saved_pct.abs(),
        report.elapsed_ms,
        report.throughput_mbs,
    );
    if report.deduped_streams > 0 || report.recompressed_streams > 0 || report.stripped_objects > 0 {
        println!(
            "  {}streams{}    recompressed={}  deduped={}  stripped={}",
            t.dim, t.rst, report.recompressed_streams, report.deduped_streams, report.stripped_objects
        );
    }
    Ok(())
}

fn cmd_extract(args: &[String]) -> AppResult<()> {
    let mut file: Option<&str> = None;
    let mut mode = "text";
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--mode" | "-m" => mode = next_val(args, &mut i, "--mode")?,
            s if s.starts_with('-') => return Err(AppError::invalid(format!("unknown flag '{s}'"))),
            s => file = Some(s),
        }
        i += 1;
    }
    let path = file.ok_or_else(|| AppError::invalid("extract requires <file>"))?;
    let bytes = read_pdf(path)?;
    match mode {
        "text" => {
            let sizes = backends::pdf_page_sizes(&bytes)?;
            for p in 1..=sizes.len() {
                let (_, _, text, _) = backends::extract_words_page(&bytes, p)?;
                println!("── page {p} ──");
                println!("{text}");
            }
        }
        "tables" => {
            let tables = inspect::extract_tables(&bytes, 0)?;
            if let Some(arr) = tables.get_arr("tables") {
                if arr.is_empty() {
                    println!("(no tables detected)");
                } else {
                    for tbl in arr {
                        println!(
                            "── page {} · table {} ──",
                            tbl.get_usize("page").unwrap_or(0),
                            tbl.get_usize("index").unwrap_or(0)
                        );
                        println!("{}", tbl.get_str("markdown").unwrap_or(""));
                    }
                }
            }
        }
        "images" => {
            let info = inspect::extract_images_info(&bytes)?;
            if let Some(arr) = info.get_arr("images") {
                if arr.is_empty() {
                    println!("(no images)");
                } else {
                    println!("  {:>4} {:>5} {:>11} {:<8} {:>9}", "idx", "page", "dim", "color", "size");
                    for img in arr {
                        let dim = format!(
                            "{}x{}",
                            img.get_usize("width").unwrap_or(0),
                            img.get_usize("height").unwrap_or(0)
                        );
                        println!(
                            "  {:>4} {:>5} {:>11} {:<8} {:>9}",
                            img.get_usize("index").unwrap_or(0),
                            img.get_usize("page").unwrap_or(0),
                            dim,
                            img.get_str("color").unwrap_or("-"),
                            human_bytes(img.get("size").and_then(|v| v.as_u64()).unwrap_or(0)),
                        );
                    }
                }
            }
        }
        "links" => {
            let info = inspect::extract_links(&bytes)?;
            if let Some(arr) = info.get_arr("links") {
                if arr.is_empty() {
                    println!("(no links)");
                } else {
                    for l in arr {
                        println!(
                            "  p.{:<3}  {}",
                            l.get_usize("page").unwrap_or(0),
                            l.get_str("uri").unwrap_or("")
                        );
                    }
                }
            }
        }
        "attachments" => {
            let info = inspect::list_attachments(&bytes)?;
            if let Some(arr) = info.get_arr("attachments") {
                if arr.is_empty() {
                    println!("(no attachments)");
                } else {
                    for a in arr {
                        println!(
                            "  {:<36} {}",
                            a.get_str("name").unwrap_or("-"),
                            human_bytes(a.get("size").and_then(|v| v.as_u64()).unwrap_or(0)),
                        );
                    }
                }
            }
        }
        "json" => {
            let name = Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(path);
            let bundle = crate::json_obj! {
                "doc" => inspect::doc_summary(&bytes, name, Some(path), false)?,
                "outline" => inspect::get_outline(&bytes)?,
                "tables" => inspect::extract_tables(&bytes, 0)?,
                "images" => inspect::extract_images_info(&bytes)?,
                "links" => inspect::extract_links(&bytes)?,
                "fonts" => inspect::extract_fonts(&bytes)?,
                "attachments" => inspect::list_attachments(&bytes)?,
            };
            println!("{}", bundle.to_pretty_string());
        }
        other => {
            return Err(AppError::invalid(format!(
                "invalid --mode '{other}' (expected text|tables|images|links|attachments|json)"
            )));
        }
    }
    Ok(())
}

fn cmd_outline(args: &[String]) -> AppResult<()> {
    let mut file: Option<&str> = None;
    let mut out: Option<&str> = None;
    let mut auto = false;
    let mut save = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--auto" => auto = true,
            "--save" => save = true,
            "-o" | "--output" => out = Some(next_val(args, &mut i, "-o")?),
            s if s.starts_with('-') => return Err(AppError::invalid(format!("unknown flag '{s}'"))),
            s => file = Some(s),
        }
        i += 1;
    }
    let path = file.ok_or_else(|| AppError::invalid("outline requires <file>"))?;
    let bytes = read_pdf(path)?;
    let data = if auto {
        inspect::auto_outline(&bytes)?
    } else {
        inspect::get_outline(&bytes)?
    };
    let items_json = data.get_arr("items").cloned().unwrap_or_default();
    if items_json.is_empty() {
        println!("(no outline entries)");
    } else {
        for it in &items_json {
            let level = it.get_usize("level").unwrap_or(1).max(1);
            let indent = "  ".repeat(level - 1);
            println!(
                "{indent}{}  p.{}",
                it.get_str("title").unwrap_or("Untitled"),
                it.get_usize("page").unwrap_or(1),
            );
        }
    }
    if save {
        let items: Vec<OutlineItem> = items_json
            .iter()
            .enumerate()
            .map(|(idx, v)| OutlineItem {
                id: format!("bm-{idx}"),
                title: v.get_str("title").unwrap_or("Untitled").to_string(),
                page: v.get_usize("page").unwrap_or(1).max(1),
                level: v.get_usize("level").unwrap_or(1).clamp(1, 6),
            })
            .collect();
        let saved = inspect::save_outline(&bytes, &items)?;
        let dest = out.unwrap_or(path);
        write_pdf(dest, &saved)?;
        let t = Theme::stdout();
        println!(
            "{}saved{} {} outline item(s) → {dest}",
            t.acc,
            t.rst,
            items.len()
        );
    }
    Ok(())
}

fn cmd_bates(args: &[String]) -> AppResult<()> {
    let mut file: Option<&str> = None;
    let mut out: Option<&str> = None;
    let mut prefix = "EX-";
    let mut suffix = "";
    let mut start: u64 = 1;
    let mut digits: usize = 5;
    let mut position = "bottom-right";
    let mut page_spec = "all";
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--prefix" => prefix = next_val(args, &mut i, "--prefix")?,
            "--suffix" => suffix = next_val(args, &mut i, "--suffix")?,
            "--start" => {
                start = next_val(args, &mut i, "--start")?
                    .parse::<u64>()
                    .map_err(|_| AppError::invalid("invalid --start"))?;
            }
            "--digits" => {
                digits = next_val(args, &mut i, "--digits")?
                    .parse::<usize>()
                    .map_err(|_| AppError::invalid("invalid --digits"))?;
            }
            "--position" => position = next_val(args, &mut i, "--position")?,
            "--pages" => page_spec = next_val(args, &mut i, "--pages")?,
            "-o" | "--output" => out = Some(next_val(args, &mut i, "-o")?),
            s if s.starts_with('-') => return Err(AppError::invalid(format!("unknown flag '{s}'"))),
            s => file = Some(s),
        }
        i += 1;
    }
    let path = file.ok_or_else(|| AppError::invalid("bates requires <file>"))?;
    let out_path = out.ok_or_else(|| AppError::invalid("bates requires -o <out>"))?;
    let bytes = read_pdf(path)?;
    let stamped = annotations::apply_bates(
        &bytes,
        prefix,
        suffix,
        start,
        digits.clamp(1, 12),
        position,
        9.0,
        (0.27, 0.27, 0.25),
        page_spec,
    )?;
    write_pdf(out_path, &stamped)?;
    let t = Theme::stdout();
    println!(
        "{}bates{} {prefix}{start:0digits$}{suffix} → {out_path}",
        t.acc, t.rst
    );
    Ok(())
}

fn cmd_watermark(args: &[String]) -> AppResult<()> {
    let mut file: Option<&str> = None;
    let mut out: Option<&str> = None;
    let mut text: Option<&str> = None;
    let mut tiled = false;
    let mut angle: f64 = -35.0;
    let mut size: f64 = 44.0;
    let mut opacity: f64 = 0.14;
    let mut color = (0.85, 0.31, 0.16);
    let mut page_spec = "all";
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--text" => text = Some(next_val(args, &mut i, "--text")?),
            "--tiled" => tiled = true,
            "--angle" => {
                angle = next_val(args, &mut i, "--angle")?
                    .parse::<f64>()
                    .map_err(|_| AppError::invalid("invalid --angle"))?;
            }
            "--size" => {
                size = next_val(args, &mut i, "--size")?
                    .parse::<f64>()
                    .map_err(|_| AppError::invalid("invalid --size"))?;
            }
            "--opacity" => {
                opacity = next_val(args, &mut i, "--opacity")?
                    .parse::<f64>()
                    .map_err(|_| AppError::invalid("invalid --opacity"))?;
            }
            "--color" => {
                let c = next_val(args, &mut i, "--color")?;
                color = parse_hex_color(c, color);
            }
            "--pages" => page_spec = next_val(args, &mut i, "--pages")?,
            "-o" | "--output" => out = Some(next_val(args, &mut i, "-o")?),
            s if s.starts_with('-') => return Err(AppError::invalid(format!("unknown flag '{s}'"))),
            s => file = Some(s),
        }
        i += 1;
    }
    let path = file.ok_or_else(|| AppError::invalid("watermark requires <file>"))?;
    let wm_text = text.ok_or_else(|| AppError::invalid("watermark requires --text T"))?;
    let out_path = out.ok_or_else(|| AppError::invalid("watermark requires -o <out>"))?;
    let bytes = read_pdf(path)?;
    let marked = annotations::apply_watermark(
        &bytes, wm_text, page_spec, tiled, angle, size, opacity, color,
    )?;
    write_pdf(out_path, &marked)?;
    let t = Theme::stdout();
    println!("{}watermarked{} \"{wm_text}\" → {out_path}", t.acc, t.rst);
    Ok(())
}

fn cmd_booklet(args: &[String]) -> AppResult<()> {
    let mut file: Option<&str> = None;
    let mut out: Option<&str> = None;
    let mut size = "letter";
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--size" => size = next_val(args, &mut i, "--size")?,
            "-o" | "--output" => out = Some(next_val(args, &mut i, "-o")?),
            s if s.starts_with('-') => return Err(AppError::invalid(format!("unknown flag '{s}'"))),
            s => file = Some(s),
        }
        i += 1;
    }
    let path = file.ok_or_else(|| AppError::invalid("booklet requires <file>"))?;
    let out_path = out.ok_or_else(|| AppError::invalid("booklet requires -o <out>"))?;
    let bytes = read_pdf(path)?;
    let imposed = pages::booklet(&bytes, size)?;
    write_pdf(out_path, &imposed)?;
    let t = Theme::stdout();
    println!("{}booklet{} ({size}) → {out_path}", t.acc, t.rst);
    Ok(())
}

fn cmd_nup(args: &[String]) -> AppResult<()> {
    let mut file: Option<&str> = None;
    let mut out: Option<&str> = None;
    let mut grid = "2x2";
    let mut size = "letter";
    let mut margin: f64 = 16.0;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--grid" => grid = next_val(args, &mut i, "--grid")?,
            "--size" => size = next_val(args, &mut i, "--size")?,
            "--margin" => {
                margin = next_val(args, &mut i, "--margin")?
                    .parse::<f64>()
                    .map_err(|_| AppError::invalid("invalid --margin"))?;
            }
            "-o" | "--output" => out = Some(next_val(args, &mut i, "-o")?),
            s if s.starts_with('-') => return Err(AppError::invalid(format!("unknown flag '{s}'"))),
            s => file = Some(s),
        }
        i += 1;
    }
    let path = file.ok_or_else(|| AppError::invalid("nup requires <file>"))?;
    let out_path = out.ok_or_else(|| AppError::invalid("nup requires -o <out>"))?;
    let bytes = read_pdf(path)?;
    let laid_out = pages::nup(&bytes, grid, size, margin)?;
    write_pdf(out_path, &laid_out)?;
    let t = Theme::stdout();
    println!("{}nup{} ({grid}, {size}) → {out_path}", t.acc, t.rst);
    Ok(())
}

fn cmd_crop(args: &[String]) -> AppResult<()> {
    let mut file: Option<&str> = None;
    let mut out: Option<&str> = None;
    let mut margin: f64 = 18.0;
    let mut page_spec = "all";
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--margin" => {
                margin = next_val(args, &mut i, "--margin")?
                    .parse::<f64>()
                    .map_err(|_| AppError::invalid("invalid --margin"))?;
            }
            "--pages" => page_spec = next_val(args, &mut i, "--pages")?,
            "-o" | "--output" => out = Some(next_val(args, &mut i, "-o")?),
            s if s.starts_with('-') => return Err(AppError::invalid(format!("unknown flag '{s}'"))),
            s => file = Some(s),
        }
        i += 1;
    }
    let path = file.ok_or_else(|| AppError::invalid("crop requires <file>"))?;
    let out_path = out.ok_or_else(|| AppError::invalid("crop requires -o <out>"))?;
    let bytes = read_pdf(path)?;
    let cropped = pages::crop(&bytes, page_spec, "auto", margin, 0.0, 0.0, 0.0, 0.0)?;
    write_pdf(out_path, &cropped)?;
    let t = Theme::stdout();
    println!("{}cropped{} ({margin}pt margin) → {out_path}", t.acc, t.rst);
    Ok(())
}

fn cmd_linearize(args: &[String]) -> AppResult<()> {
    let mut file: Option<&str> = None;
    let mut out: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => out = Some(next_val(args, &mut i, "-o")?),
            s if s.starts_with('-') => return Err(AppError::invalid(format!("unknown flag '{s}'"))),
            s => file = Some(s),
        }
        i += 1;
    }
    let path = file.ok_or_else(|| AppError::invalid("linearize requires <file>"))?;
    let out_path = out.ok_or_else(|| AppError::invalid("linearize requires -o <out>"))?;
    let bytes = read_pdf(path)?;
    let lin = inspect::linearize_pdf(&bytes)?;
    write_pdf(out_path, &lin)?;
    let t = Theme::stdout();
    println!(
        "{}linearized{} → {out_path} ({})",
        t.acc,
        t.rst,
        human_bytes(lin.len() as u64)
    );
    Ok(())
}

fn truncate(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else if max_chars > 1 {
        let mut out: String = s.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    } else {
        s.chars().take(max_chars).collect()
    }
}
