//! Shared harness for the hostile batteries.

use super::Sandbox;

/// A labelled case: the argv sequences to run, in order, on a fresh hostile
/// base.
pub type Case = (&'static str, &'static [&'static [&'static str]]);

pub fn run(sandbox: &Sandbox, cases: &[Case]) {
    for &(label, steps) in cases {
        sandbox.invariant(label, steps);
    }
}
