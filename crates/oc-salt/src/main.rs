//! Prints the smallest salt that makes a new coin's address end in `CLKR` with bump 255. Exits with 2
//! if an argument is wrong.

use solana_address::Address;
use std::num::NonZeroU64;
use std::process::ExitCode;

const USAGE: &str = "usage: oc-salt <program-id> <agent> <launch-count> <threads>";

/// Far above it, the tool would only start threads for hours, or crash.
const MAX_THREADS: u64 = 1024;

fn parse(args: &[String]) -> Result<(Address, Address, u32, NonZeroU64), String> {
    let [program, agent, launch_count, threads] = args else {
        return Err(USAGE.into());
    };
    Ok((
        program
            .parse()
            .map_err(|_| format!("bad program id {program}"))?,
        agent.parse().map_err(|_| format!("bad agent {agent}"))?,
        launch_count
            .parse()
            .map_err(|_| format!("bad launch count {launch_count}"))?,
        threads
            .parse()
            .ok()
            .filter(|count: &NonZeroU64| count.get() <= MAX_THREADS)
            .ok_or_else(|| format!("bad thread count {threads}, use 1 to {MAX_THREADS}"))?,
    ))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse(&args) {
        Ok((program, agent, launch_count, threads)) => {
            let salt = oc_salt::smallest_salt(&program, &agent, launch_count, threads);
            println!("{salt}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(2)
        }
    }
}
