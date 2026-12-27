//! Prints a file with JSON settings, or shows what a printer can do:
//! `print list`, `print caps <printer>`, `print <printer> <file> ['{…}'] [output]`.
use jambatan_core::DocFormat;
use jambatan_engine::{PrintRequest, system_backend};
use std::sync::atomic::AtomicBool;

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_writer(std::io::stderr).init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let b = system_backend(&std::env::temp_dir().join("jambatan-example"), false);
    match &args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["list"] => println!("{}", serde_json::to_string_pretty(&b.list()?)?),
        ["caps", p] => println!("{}", serde_json::to_string_pretty(&b.caps(p)?)?),
        [printer, file, rest @ ..] => {
            let data = std::fs::read(file)?;
            let settings = rest.first().map_or(Ok(Default::default()), |s| serde_json::from_str(s))?;
            let out = b.print(&PrintRequest {
                printer,
                document: file.as_ref(),
                format: DocFormat::sniff(&data).unwrap_or(DocFormat::Raw),
                doc_name: "Jambatan test",
                settings: &settings,
                preset: None,
                output: rest.get(1).map(Into::into),
                cancelled: &AtomicBool::new(false),
            })?;
            println!("{out:?}");
            for _ in 0..60 {
                let s = out.spool_id.map(|id| b.spool_state(printer, id)).transpose()?;
                println!("{s:?}");
                if !matches!(s, Some(jambatan_engine::SpoolState::Active(_))) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        }
        _ => anyhow::bail!("see the top of this file for how to use it"),
    }
    Ok(())
}
