//! Deterministic, fast, zero-dependency PRNG (`Xoshiro256**` seeded with SplitMix64).
//! Ensures reproducible lesson generation, testing, and bot pace simulation across desktop and WASM.

#[derive(Debug, Clone)]
pub struct Rng {
    state: [u64; 4],
}

impl Rng {
    pub fn from_seed(mut seed: u64) -> Self {
        if seed == 0 {
            seed = 0x9E37_79B9_7F4A_7C15;
        }
        let mut next_sm = || {
            seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = seed;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        Self {
            state: [next_sm(), next_sm(), next_sm(), next_sm()],
        }
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        let result = self.state[1]
            .wrapping_mul(5)
            .rotate_left(7)
            .wrapping_mul(9);
        let t = self.state[1] << 17;

        self.state[2] ^= self.state[0];
        self.state[3] ^= self.state[1];
        self.state[1] ^= self.state[2];
        self.state[0] ^= self.state[3];

        self.state[2] ^= t;
        self.state[3] = self.state[3].rotate_left(45);

        result
    }

    /// Uniform `f64` in `[0.0, 1.0)`.
    #[inline]
    pub fn next_f64(&mut self) -> f64 {
        // Use top 53 bits for full f64 significand precision.
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }

    #[inline]
    pub fn next_usize(&mut self, bound: usize) -> usize {
        if bound <= 1 {
            return 0;
        }
        (self.next_u64() % (bound as u64)) as usize
    }

    pub fn choose<'a, T>(&mut self, slice: &'a [T]) -> Option<&'a T> {
        if slice.is_empty() {
            None
        } else {
            Some(&slice[self.next_usize(slice.len())])
        }
    }

    pub fn weighted_choose<'a, T, F>(&mut self, slice: &'a [T], weight_fn: F) -> Option<&'a T>
    where
        F: Fn(&T) -> f64,
    {
        if slice.is_empty() {
            return None;
        }
        let total: f64 = slice.iter().map(|item| weight_fn(item).max(0.0)).sum();
        if total <= 0.0 || !total.is_finite() {
            return self.choose(slice);
        }
        let mut cursor = self.next_f64() * total;
        for item in slice {
            let w = weight_fn(item).max(0.0);
            if cursor < w {
                return Some(item);
            }
            cursor -= w;
        }
        slice.last()
    }

    pub fn shuffle<T>(&mut self, slice: &mut [T]) {
        for i in (1..slice.len()).rev() {
            let j = self.next_usize(i + 1);
            slice.swap(i, j);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rng_is_deterministic_and_uniform() {
        let mut a = Rng::from_seed(42);
        let mut b = Rng::from_seed(42);
        for _ in 0..100 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
        let mut sum = 0.0;
        let n = 10_000;
        for _ in 0..n {
            let v = a.next_f64();
            assert!((0.0..1.0).contains(&v));
            sum += v;
        }
        let mean = sum / (n as f64);
        assert!((mean - 0.5).abs() < 0.02, "unexpected mean {mean}");
    }
}
