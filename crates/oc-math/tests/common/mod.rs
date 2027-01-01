//! Random numbers for the tests: fixed seeds, the same sequence on every machine.

pub struct SplitMix64(u64);

impl SplitMix64 {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// A number of 1 to `max_digits` digits, every length equally likely.
    pub fn amount(&mut self, max_digits: u64) -> u64 {
        let low = 10u64.pow(self.below(max_digits) as u32);
        low + self.below(9 * low)
    }
}
