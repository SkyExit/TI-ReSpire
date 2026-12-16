mod mcp;

use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::AtomicBool;

use anyhow::{Context, Result, bail};
use ti_basic::{
    Limits, RunOutcome, Session as CalcSession, compile, parse_definition, run_in_session,
};
use ti_library::{Expected, LibraryCatalog, OpenDocumentOverlay};
use ti_tns::Document;
use ti_usb::{DevicePath, Session};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["--version"] | ["-V"] | ["version"] => {
            println!("{}", env!("CARGO_PKG_VERSION"));
        }
        ["mcp"] => mcp::run_stdio()?,
        ["check", file] => {
            let text = std::fs::read_to_string(file)?;
            compile(&parse_definition(&text)?)?;
            println!("Syntax OK");
        }
        ["build", target, sources @ ..] if !sources.is_empty() => {
            let mut document = Document::new();
            for source in sources {
                let text = std::fs::read_to_string(source).with_context(|| source.to_string())?;
                document.problems[0]
                    .add_definition(parse_definition(&text).with_context(|| source.to_string())?)?;
            }
            let target = Path::new(target);
            if !ti_library::is_tns(target) {
                bail!("Ziel muss eine .tns-Datei sein");
            }
            let name = target
                .file_stem()
                .and_then(|name| name.to_str())
                .context("Dateiname fehlt")?;
            ti_library::save(target, &document.encode(name)?, Expected::Missing)?;
            println!("{}", target.display());
        }
        ["inspect", file] => {
            let document = open(file)?;
            if let Some(reason) = document.read_only() {
                println!("Schreibgeschützt: {reason}");
            }
            println!("{}", document.entry_names().collect::<Vec<_>>().join(", "));
            for problem in &document.problems {
                println!(
                    "Problem {} ({} weitere Anwendungen)",
                    problem.number, problem.foreign_pages
                );
                if let Some(reason) = &problem.read_only {
                    println!("  Schreibgeschützt: {reason}");
                }
                for definition in &problem.definitions {
                    let routine = &definition.routine;
                    println!(
                        "  {:?} {:?} {}{}",
                        routine.access,
                        routine.kind,
                        routine.signature(),
                        if definition.read_only {
                            " (schreibgeschützt)"
                        } else {
                            ""
                        }
                    );
                }
            }
        }
        ["entry", file, entry] => {
            io::stdout().write_all(&open(file)?.entry(entry)?)?;
        }
        ["scratchpad-reference", file] => {
            let snap = open(file)?.calculator_snapshot()?;
            let rows: Vec<_> = snap
                .rows
                .into_iter()
                .map(|row| {
                    serde_json::json!({
                        "problem": row.problem,
                        "widget": row.widget,
                        "input": row.input,
                        "executed": row.executed,
                        "display_result": row.display_result,
                        "full_result": row.full_result,
                        "interactive_output": row.interactive_output,
                        "settings": {
                            "angle_mode": row.settings.angle_mode,
                            "calc_mode": row.settings.calc_mode,
                            "complex_format": row.settings.complex_format,
                        },
                        "context": row.context,
                    })
                })
                .collect();
            let mut output = io::stdout().lock();
            serde_json::to_writer_pretty(
                &mut output,
                &serde_json::json!({
                    "source": "saved_tns",
                    "document_settings": {
                        "angle_mode": snap.document_settings.angle_mode,
                        "calc_mode": snap.document_settings.calc_mode,
                        "complex_format": snap.document_settings.complex_format,
                    },
                    "effective_settings": {
                        "angle_mode": snap.effective_settings.angle_mode,
                        "calc_mode": snap.effective_settings.calc_mode,
                        "complex_format": snap.effective_settings.complex_format,
                    },
                    "pending_expression": snap.pending_expression,
                    "pending_cursor": snap.pending_cursor,
                    "calculations": rows,
                }),
            )?;
            writeln!(output)?;
        }
        ["run", file, expression] => {
            let file_path = Path::new(file);
            let document = open(file)?;
            let name = file_path
                .file_stem()
                .and_then(|name| name.to_str())
                .context("Dateiname fehlt")?;
            let mut catalog = LibraryCatalog::new();
            let overlay = OpenDocumentOverlay {
                name,
                path: Some(file_path),
                origin: "local",
                is_draft: false,
                problem_index: 0,
                document: &document,
            };
            let libs = catalog.build_library_set(file_path.parent(), Some(name), 0, &[overlay]);
            let mut session = CalcSession::new();
            let execution = match run_in_session(
                expression,
                &libs,
                &mut session,
                &[],
                &AtomicBool::new(false),
                Limits::default(),
            )? {
                RunOutcome::Completed(exec) => exec,
                RunOutcome::NeedsInput { prompt, .. } => {
                    bail!(
                        "Fehlende Eingabe für Request \"{}\" (Zeile {})",
                        prompt.prompt,
                        prompt.line
                    )
                }
            };
            for line in execution.display {
                println!(
                    "{}",
                    line.iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(" ")
                );
            }
            if let Some(value) = execution.result {
                println!("{value}");
            }
        }
        ["devices"] => {
            for device in ti_usb::devices()? {
                println!(
                    "{} ({})",
                    device.label(),
                    device.serial().unwrap_or("ohne USB-Seriennummer")
                );
            }
        }
        ["device-info"] => {
            let info = connect()?.info()?;
            println!(
                "{} · TI-OS {} · {} von {} Bytes frei",
                info.model, info.os, info.storage_free, info.storage_total
            );
        }
        ["device-list", path] => {
            for entry in connect()?.list(&DevicePath::parse(path)?)? {
                println!(
                    "{}  {}  {}",
                    if entry.folder { "Ordner" } else { "Datei" },
                    entry.size,
                    entry.path
                );
            }
        }
        ["device-stat", path] => {
            let entry = connect()?.stat(&DevicePath::parse(path)?)?;
            println!(
                "{} · {} Bytes · Zeitfeld {}",
                entry.path, entry.size, entry.device_date
            );
        }
        ["pull", source, target] => {
            let bytes = connect()?.download(&DevicePath::parse(source)?)?;
            ti_library::save(Path::new(target), &bytes, Expected::Missing)?;
        }
        ["push", source, target] => {
            let bytes = ti_library::read(Path::new(source))?;
            connect()?.upload_verified(
                &DevicePath::parse(target)?,
                ti_usb::Expected::Missing,
                &bytes,
                |_| Ok(()),
            )?;
            println!("Übertragung und Rückleseprüfung abgeschlossen");
        }
        ["screenshot", target] => {
            let frame = connect()?.screenshot()?;
            let png = frame.to_png();
            std::fs::write(target, &png)?;
            println!("{}x{} · {} Bytes -> {target}", frame.width, frame.height, png.len());
        }
        ["live-probe"] => {
            run_live_probe(None, 1)?;
        }
        ["live-probe", target] => {
            run_live_probe(Some(target), 1)?;
        }
        ["live-probe", target, count] => {
            let count = count.parse::<usize>().context("Ungültige Frame-Anzahl")?.clamp(1, 60);
            run_live_probe(Some(target), count)?;
        }
        _ => {
            println!(
                "TI-ReSpire {}\n\
                --version\n\
                mcp\n\
                check QUELLE\n\
                build DOKUMENT.tns QUELLE [QUELLE …]\n\
                inspect DOKUMENT.tns\n\
                entry DOKUMENT.tns Document.xml\n\
                scratchpad-reference DOKUMENT.tns\n\
                run DOKUMENT.tns AUSDRUCK\n\
                devices | device-info | device-list PFAD | device-stat PFAD\n\
                screenshot ZIEL.png | live-probe [ZIEL.png [ANZAHL]]\n\
                pull GERÄTEPFAD DOKUMENT.tns | push DOKUMENT.tns GERÄTEPFAD",
                env!("CARGO_PKG_VERSION")
            );
        }
    }
    Ok(())
}

fn run_live_probe(target: Option<&str>, count: usize) -> Result<()> {
    let mut session = connect()?;
    let mut stream = session.open_presentation();
    let mut last_png = Vec::new();
    for i in 1..=count {
        let update = stream.next_frame(50)?;
        if i == count && target.is_some() {
            last_png = update.frame.to_png();
        }
        println!(
            "frame={i}/{count} keyframe={} {}x{} keys={:?}",
            update.is_keyframe, update.frame.width, update.frame.height, update.keys
        );
    }
    if let Some(path) = target {
        std::fs::write(path, &last_png)?;
        println!("saved {} Bytes -> {path}", last_png.len());
    }
    let _ = stream.close();
    Ok(())
}

fn open(path: &str) -> Result<Document> {
    Ok(Document::read(ti_library::read(Path::new(path))?)?)
}

fn connect() -> Result<Session> {
    let devices = ti_usb::devices()?;
    match devices.as_slice() {
        [device] => Ok(device.open()?),
        [] => bail!("Kein TI-Nspire CX II per USB erkannt"),
        _ => bail!("Mehr als ein Rechner erkannt. Gerät in der Desktop-App auswählen."),
    }
}
