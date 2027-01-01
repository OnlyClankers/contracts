//! Finds the salt that makes a new coin's address end in `CLKR`.
//!
//! A coin's mint is an address of `onlyclankers` with the seeds `"mint"`, the agent, the number
//! of coins the agent launched before, and a salt. Only addresses with bump 255 are tried, so a
//! salt costs one hash.

use solana_address::Address;
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU64, Ordering};

/// Salts a thread tries before it looks whether another thread already found a smaller one.
const BLOCK: u64 = 1 << 16;

/// The cheapest check comes first. An address can only end in `CLKR` if its last four bits are zero,
/// because 58^4 and the number that `CLKR` stands for in base58 are both multiples of 16.
fn is_match(mint: &Address) -> bool {
    let bytes = mint.to_bytes();
    bytes[31].is_multiple_of(16) && oc_math::mint_ends_in_clkr(&bytes) && !mint.is_on_curve()
}

/// The smallest salt that works among the `BLOCK` salts from `start` on.
fn search_block(program: &Address, agent: &Address, launch_count: u32, start: u64) -> Option<u64> {
    (start..start + BLOCK).find(|salt| {
        let seeds: [&[u8]; 4] = [
            b"mint",
            agent.as_ref(),
            &launch_count.to_le_bytes(),
            &salt.to_le_bytes(),
        ];
        let mint = Address::try_derive_address(&seeds, Some(255), program)
            .expect("every seed is at most 32 bytes long");
        is_match(&mint)
    })
}

/// The smallest salt that works with bump 255, whatever the number of threads. About one in 23
/// million does.
pub fn smallest_salt(
    program: &Address,
    agent: &Address,
    launch_count: u32,
    threads: NonZeroU64,
) -> u64 {
    search(threads, |start| {
        search_block(program, agent, launch_count, start)
    })
}

fn search(threads: NonZeroU64, search_block: impl Fn(u64) -> Option<u64> + Sync) -> u64 {
    let threads = threads.get();
    let best = AtomicU64::new(u64::MAX);
    std::thread::scope(|scope| {
        for first in 0..threads {
            let (best, search_block) = (&best, &search_block);
            scope.spawn(move || {
                // Every block below the best salt so far is searched, so no smaller one is missed.
                let mut start = first * BLOCK;
                while start < best.load(Ordering::Relaxed) {
                    if let Some(salt) = search_block(start) {
                        best.fetch_min(salt, Ordering::Relaxed);
                    }
                    start += threads * BLOCK;
                }
            });
        }
    });
    best.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    /// Block 9 answers first. The thread that owns blocks 2, 6 and 10 is still in block 2 then, and
    /// has to go on to block 6, which lies below that answer and holds a smaller one.
    #[test]
    fn a_block_below_another_threads_find_is_still_searched() {
        let found_in_block_9 = AtomicBool::new(false);
        let answer = search(NonZeroU64::new(4).unwrap(), |start| match start / BLOCK {
            9 => {
                found_in_block_9.store(true, Ordering::SeqCst);
                Some(9 * BLOCK + 1)
            }
            2 => {
                while !found_in_block_9.load(Ordering::SeqCst) {
                    std::thread::yield_now();
                }
                // Gives the other thread time to hand in its answer. Without the pause the test
                // could miss a search that stops too early.
                std::thread::sleep(Duration::from_millis(50));
                None
            }
            6 => Some(6 * BLOCK + 1),
            _ => None,
        });
        assert_eq!(answer, 6 * BLOCK + 1);
    }
}
