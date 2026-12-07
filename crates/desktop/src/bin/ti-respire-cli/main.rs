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
        _ => {
            println!(
                "TI-ReSpire {}\n\
                --version\n\
                mcp\n\
                check QUELLE\n\
                build DOKUMENT.tns QUELLE [QUELLE …]\n\
                inspect DOKUMENT.tns\n\
                entry DOKUMENT.tns Document.xml\n\
                run DOKUMENT.tns AUSDRUCK\n\
                devices | device-info | device-list PFAD | device-stat PFAD\n\
                pull GERÄTEPFAD DOKUMENT.tns | push DOKUMENT.tns GERÄTEPFAD",
                env!("CARGO_PKG_VERSION")
            );
        }
    }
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
