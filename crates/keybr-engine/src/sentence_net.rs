//! A two-token feed-forward language model shared by the trainer and decoder.
pub type Vector = [f32; 16];

pub fn hidden(subject: &Vector, verb: &Vector) -> Vector {
    std::array::from_fn(|i| (subject[i] + verb[i]).tanh())
}

pub fn score(hidden: &Vector, output: &Vector) -> f32 {
    hidden.iter().zip(output).map(|(h, w)| h * w).sum()
}
