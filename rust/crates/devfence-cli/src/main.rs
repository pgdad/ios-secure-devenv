use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "gw") {
        std::process::exit(devfence_core::gw::main(&args[1..]));
    }
    if args.first().is_some_and(|a| a == "vm") {
        std::process::exit(devfence_core::vm::main(&args[1..]));
    }
    if args.first().is_some_and(|a| a == "audit") {
        std::process::exit(devfence_core::audit::main(&args[1..]));
    }
    if args.first().is_some_and(|a| a == "watch") {
        std::process::exit(devfence_core::watch::main(&args[1..]));
    }
    if args.first().is_some_and(|a| a == "guard") {
        std::process::exit(devfence_core::run::guard(&args[1..]));
    }
    if args.first().is_some_and(|a| a == "doctor") {
        std::process::exit(devfence_core::doctor::main(&args[1..]));
    }
    if args.first().is_some_and(|a| a == "run") {
        std::process::exit(devfence_core::run::main(&args[1..]));
    }
    let outcome = devfence_core::cli::run(&args);
    let _ = std::io::stdout().write_all(outcome.stdout.as_bytes());
    let _ = std::io::stderr().write_all(outcome.stderr.as_bytes());
    std::process::exit(outcome.code);
}
