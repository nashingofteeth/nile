//! JSON-valued action flags kept out of the main parity table so that file
//! stays under the line budget.

pub const SLOT_CASES: &[&[&str]] = &[
    &[
        "annotation",
        "retarget",
        "1",
        "--anchor",
        "'{\"on\":\"sequence\",\"time\":\"0/1\"}'",
    ],
    &[
        "replace-range",
        "--at",
        "1",
        "--to",
        "2",
        "--segments",
        "'[{\"Gap\":{\"duration\":\"1/1\"}}]'",
    ],
    &[
        "adjustment",
        "add",
        "--at",
        "1",
        "--frames",
        "30",
        "--track",
        "2",
    ],
];

/// Alternate spellings reused across slots; kept out of the one-per-slot sweep.
pub const EXTRA_CASES: &[&[&str]] = &[&[
    "replace-range",
    "--at",
    "1",
    "--to",
    "2",
    "--segments",
    "'[{\"Gap\":{\"duration\":\"1/1\"}}]'",
    "--track",
    "2",
]];
