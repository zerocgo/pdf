#![forbid(unsafe_code)]

use std::{env, process};

use scarf::codegen::{GenerateOptions, generate};

fn main() {
    let mut opts = GenerateOptions::new("rust/native/src/lib.rs", ".", "pdf");
    opts.lib_name = "zerocgo_pdf".to_string();

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--embed-dir" => {
                opts.embed_dir = Some(args.next().unwrap_or_else(|| {
                    eprintln!("--embed-dir requires a value");
                    process::exit(1);
                }));
            }
            "--embed-gzip" => opts.embed_gzip = true,
            other => {
                eprintln!("unknown argument: {other}");
                process::exit(1);
            }
        }
    }

    if let Err(err) = generate(&opts) {
        eprintln!("codegen error: {err}");
        process::exit(1);
    }
}
