fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Only ever the system hosts file: an elevated program must not edit a path it is given.
    let hosts: Vec<String> = args
        .iter()
        .flat_map(|a| a.split_whitespace())
        .filter(|a| *a != "--clear")
        .map(str::to_string)
        .collect();
    if args.is_empty() {
        std::process::exit(2);
    }
    if let Err(e) = devstack_core::hosts::apply(&devstack_core::hosts::system_path(), &hosts) {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}
