//! What the chart refuses of the CPU guard of run pods (`runPods.cpuGuard`), by name.

use super::cases::{Case, refused, renders};

/// Run pods and the guard on, with its defaults.
pub const GUARD: [&str; 2] = ["runPods.enabled=true", "runPods.cpuGuard.enabled=true"];

/// On top of [`GUARD`].
pub const ON: &[Case] = &[
    refused(
        "refused: an unknown key of the guard",
        "runPods.cpuGuard.surprise is not a setting",
        &["runPods.cpuGuard.surprise=1"],
    ),
    refused(
        "refused: an action that is neither flag nor stop",
        "runPods.cpuGuard.action must be flag or stop",
        &["runPods.cpuGuard.action=kill"],
    ),
    refused(
        "refused: a source that is not metrics-api",
        "runPods.cpuGuard.source must be metrics-api",
        &["runPods.cpuGuard.source=cgroup"],
    ),
    refused(
        "refused: sampleSecs 9 (10 to 300, whole)",
        "runPods.cpuGuard.sampleSecs must be a whole number from 10 to 300",
        &["json:runPods.cpuGuard.sampleSecs=9"],
    ),
    refused(
        "refused: sampleSecs 301 (10 to 300, whole)",
        "runPods.cpuGuard.sampleSecs must be a whole number from 10 to 300",
        &["json:runPods.cpuGuard.sampleSecs=301"],
    ),
    refused(
        "refused: sampleSecs 1.5 (10 to 300, whole)",
        "runPods.cpuGuard.sampleSecs must be a whole number from 10 to 300",
        &["json:runPods.cpuGuard.sampleSecs=1.5"],
    ),
    refused(
        "refused: quietSecs 59 (60 to 3600)",
        "runPods.cpuGuard.quietSecs must be a whole number from 60 to 3600",
        &["runPods.cpuGuard.quietSecs=59"],
    ),
    refused(
        "refused: quietSecs 3601 (60 to 3600)",
        "runPods.cpuGuard.quietSecs must be a whole number from 60 to 3600",
        &["runPods.cpuGuard.quietSecs=3601"],
    ),
    refused(
        "refused: sustainedSecs 119 (120 to 7200)",
        "runPods.cpuGuard.sustainedSecs must be a whole number from 120 to 7200",
        &["runPods.cpuGuard.sustainedSecs=119"],
    ),
    refused(
        "refused: sustainedSecs 7201 (120 to 7200)",
        "runPods.cpuGuard.sustainedSecs must be a whole number from 120 to 7200",
        &["runPods.cpuGuard.sustainedSecs=7201"],
    ),
    refused(
        "refused: warmupSecs 901 (0 to 900)",
        "runPods.cpuGuard.warmupSecs must be a whole number from 0 to 900",
        &["runPods.cpuGuard.warmupSecs=901"],
    ),
    refused(
        "refused: warmupSecs -1 (0 to 900)",
        "runPods.cpuGuard.warmupSecs must be a whole number from 0 to 900",
        &["runPods.cpuGuard.warmupSecs=-1"],
    ),
    refused(
        "refused: highFraction 0.49 (0.5 to 1.0)",
        "runPods.cpuGuard.highFraction must be a number from 0.5 to 1.0",
        &["json:runPods.cpuGuard.highFraction=0.49"],
    ),
    refused(
        "refused: highFraction 1.01 (0.5 to 1.0)",
        "runPods.cpuGuard.highFraction must be a number from 0.5 to 1.0",
        &["json:runPods.cpuGuard.highFraction=1.01"],
    ),
    refused(
        "refused: highFraction 2 (0.5 to 1.0)",
        "runPods.cpuGuard.highFraction must be a number from 0.5 to 1.0",
        &["json:runPods.cpuGuard.highFraction=2"],
    ),
    refused(
        "refused: highFraction 0 (0.5 to 1.0)",
        "runPods.cpuGuard.highFraction must be a number from 0.5 to 1.0",
        &["json:runPods.cpuGuard.highFraction=0"],
    ),
    refused(
        "refused: warnSecs 1 (0, or 600 to 86400)",
        "runPods.cpuGuard.warnSecs must be 0 (off) or a whole number from 600 to 86400",
        &["runPods.cpuGuard.warnSecs=1"],
    ),
    refused(
        "refused: warnSecs 599 (0, or 600 to 86400)",
        "runPods.cpuGuard.warnSecs must be 0 (off) or a whole number from 600 to 86400",
        &["runPods.cpuGuard.warnSecs=599"],
    ),
    refused(
        "refused: warnSecs 86401 (0, or 600 to 86400)",
        "runPods.cpuGuard.warnSecs must be 0 (off) or a whole number from 600 to 86400",
        &["runPods.cpuGuard.warnSecs=86401"],
    ),
    refused(
        "refused: a number given as text (the operator reads a number)",
        "runPods.cpuGuard.sampleSecs must be a number, not text",
        &["string:runPods.cpuGuard.sampleSecs=30"],
    ),
    refused(
        "refused: sustainedSecs under twice sampleSecs",
        "runPods.cpuGuard.sustainedSecs must be at least 2 x sampleSecs",
        &[
            "runPods.cpuGuard.sampleSecs=100",
            "runPods.cpuGuard.sustainedSecs=150",
        ],
    ),
    refused(
        "refused: quietSecs above sustainedSecs with stop",
        "runPods.cpuGuard.quietSecs must not be larger than sustainedSecs with the stop action",
        &[
            "runPods.cpuGuard.quietSecs=900",
            "runPods.cpuGuard.sustainedSecs=600",
        ],
    ),
    renders(
        "quietSecs above sustainedSecs renders with flag (only stop is refused)",
        &[
            "runPods.cpuGuard.action=flag",
            "runPods.cpuGuard.quietSecs=900",
            "runPods.cpuGuard.sustainedSecs=600",
        ],
    ),
    renders(
        "the bounds themselves render (10, 0.5, 60, 120, 0, 600 and 300, 1.0, 3600, 7200, 900, 86400)",
        &[
            "runPods.cpuGuard.sampleSecs=10",
            "json:runPods.cpuGuard.highFraction=0.5",
            "runPods.cpuGuard.quietSecs=60",
            "runPods.cpuGuard.sustainedSecs=120",
            "runPods.cpuGuard.warmupSecs=0",
            "runPods.cpuGuard.warnSecs=600",
        ],
    ),
];

/// Each on a render of its own.
pub const ALONE: &[Case] = &[
    refused(
        "refused: the guard on with run pods off (nothing to look at)",
        "runPods.cpuGuard.enabled needs runPods.enabled",
        &["runPods.cpuGuard.enabled=true"],
    ),
    refused(
        "refused: an unknown key of the guard, with the guard off",
        "runPods.cpuGuard.surprise is not a setting",
        &["runPods.enabled=true", "runPods.cpuGuard.surprise=1"],
    ),
    refused(
        "refused: a guard that is not a map",
        "runPods.cpuGuard must be a map",
        &["runPods.enabled=true", "runPods.cpuGuard=true"],
    ),
    refused(
        "refused: enabled that is not a boolean",
        "runPods.cpuGuard.enabled must be true or false",
        &[
            "runPods.enabled=true",
            "string:runPods.cpuGuard.enabled=yes",
        ],
    ),
];
