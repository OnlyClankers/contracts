//! Searches with known answers, through the library and through the command.

use std::num::NonZeroU64;
use std::process::{Command, Output};

use solana_address::Address;

const PROGRAM: Address = Address::new_from_array([7; 32]);
const AGENT: Address = Address::new_from_array([9; 32]);
const LAUNCH_COUNT: u32 = 574;
const SALT: u64 = 99_554;
const MINT: &str = "7emnUZ9RqzuvBXc8h4ndQRPVUHu8wtgMvnobFtfaCLKR";

fn smallest_salt(launch_count: u32, threads: u64) -> u64 {
    oc_salt::smallest_salt(
        &PROGRAM,
        &AGENT,
        launch_count,
        NonZeroU64::new(threads).unwrap(),
    )
}

#[test]
fn any_number_of_threads_finds_the_smallest_salt() {
    for threads in [1, 3, 8] {
        let salt = smallest_salt(LAUNCH_COUNT, threads);
        assert_eq!(salt, SALT, "with {threads} threads");

        // The address as the program derives it.
        let seeds: [&[u8]; 4] = [
            b"mint",
            AGENT.as_ref(),
            &LAUNCH_COUNT.to_le_bytes(),
            &salt.to_le_bytes(),
        ];
        let (mint, _) = Address::find_program_address(&seeds, &PROGRAM);
        assert_eq!(mint.to_string(), MINT);
    }
}

/// With salt 5,947 the address ends in `CLKR` too, but it isn't one that a program can sign for.
#[test]
fn an_address_on_the_curve_is_passed_over() {
    assert_eq!(smallest_salt(19_095, 4), 8_148);
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oc-salt"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn the_command_prints_the_salt() {
    let (program, agent) = (PROGRAM.to_string(), AGENT.to_string());
    let output = run(&[&program, &agent, "574", "4"]);
    assert!(output.status.success());
    assert_eq!(output.stdout, b"99554\n");
}

#[test]
fn a_wrong_argument_exits_with_2() {
    let (program, agent) = (&*PROGRAM.to_string(), &*AGENT.to_string());
    for args in [
        &[program, agent, "1"][..],
        &["not an address", agent, "1", "4"],
        &[program, "not an address", "1", "4"],
        &[program, agent, "-1", "4"],
        &[program, agent, "1", "0"],
        &[program, agent, "1", "1000000000"],
    ] {
        let output = run(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty() && !output.stderr.is_empty());
    }
}
