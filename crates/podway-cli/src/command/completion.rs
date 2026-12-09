//! Generated shell completion scripts for the public CLI grammar.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
};

/// Supported completion script targets.
#[derive(Clone, Copy, Debug, Eq, PartialEq, clap::ValueEnum)]
pub enum Shell {
    Bash,
    Zsh,
    Fish,
}

impl Shell {
    /// Emits a self-contained completion script. Dynamic candidates are best-effort only: the
    /// hidden CLI endpoint performs one bounded read-only query and emits nothing on failure.
    pub fn script(self) -> String {
        match self {
            Self::Bash => bash_script(),
            Self::Zsh => zsh_script(),
            Self::Fish => fish_script(),
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Flag {
    long: &'static str,
    takes_value: bool,
}

#[derive(Clone, Copy)]
struct Route {
    /// Space-separated CLI words, not the canonical wire command name.
    words: &'static str,
    flags: &'static [&'static Flag],
    values: &'static str,
    dynamic: Option<&'static str>,
}

const JSON: Flag = Flag {
    long: "json",
    takes_value: false,
};
const WORKSPACE: Flag = Flag {
    long: "workspace",
    takes_value: true,
};
const WORKTREE: Flag = Flag {
    long: "worktree",
    takes_value: true,
};
const WORKSPACE_KIND: Flag = Flag {
    long: "workspace-kind",
    takes_value: true,
};
const TIMEOUT: Flag = Flag {
    long: "timeout",
    takes_value: true,
};
const NO_COLOR: Flag = Flag {
    long: "no-color",
    takes_value: false,
};
const QUIET: Flag = Flag {
    long: "quiet",
    takes_value: false,
};
const CONTRACT_GENERATION: Flag = Flag {
    long: "contract-generation",
    takes_value: true,
};
const IDENTITY: Flag = Flag {
    long: "identity",
    takes_value: false,
};
const READ_SCHEMAS: Flag = Flag {
    long: "read-schemas",
    takes_value: false,
};
const IDEMPOTENCY_KEY: Flag = Flag {
    long: "idempotency-key",
    takes_value: true,
};
const IF_WORKSPACE_UUID: Flag = Flag {
    long: "if-workspace-uuid",
    takes_value: true,
};
const IF_SESSION_ID: Flag = Flag {
    long: "if-session-id",
    takes_value: true,
};
const SESSION_ID: Flag = Flag {
    long: "session-id",
    takes_value: true,
};
const SESSION: Flag = Flag {
    long: "session",
    takes_value: true,
};
const ATTEMPT: Flag = Flag {
    long: "attempt",
    takes_value: true,
};
const IF_CURSOR: Flag = Flag {
    long: "if-cursor",
    takes_value: true,
};
const ARCHIVED: Flag = Flag {
    long: "archived",
    takes_value: false,
};
const LIMIT: Flag = Flag {
    long: "limit",
    takes_value: true,
};
const EXECUTION: Flag = Flag {
    long: "execution",
    takes_value: true,
};
const GROUP_EXECUTION: Flag = Flag {
    long: "group-execution",
    takes_value: true,
};
const DEFINITION_DIGEST: Flag = Flag {
    long: "definition-digest",
    takes_value: true,
};
const IF_SESSION_REVISION: Flag = Flag {
    long: "if-session-revision",
    takes_value: true,
};
const IF_ATTEMPT: Flag = Flag {
    long: "if-attempt",
    takes_value: true,
};
const IF_ITEM_REVISION: Flag = Flag {
    long: "if-item-revision",
    takes_value: true,
};
const IF_GOAL_REVISION: Flag = Flag {
    long: "if-goal-revision",
    takes_value: true,
};
const YES: Flag = Flag {
    long: "yes",
    takes_value: false,
};
const WARNINGS_AS_ERRORS: Flag = Flag {
    long: "warnings-as-errors",
    takes_value: false,
};
const CANONICAL: Flag = Flag {
    long: "canonical",
    takes_value: false,
};
const CHECK: Flag = Flag {
    long: "check",
    takes_value: false,
};
const WRITE: Flag = Flag {
    long: "write",
    takes_value: false,
};
const FORMAT: Flag = Flag {
    long: "format",
    takes_value: true,
};
const TEMPLATE: Flag = Flag {
    long: "template",
    takes_value: true,
};
const REPAIR: Flag = Flag {
    long: "repair",
    takes_value: false,
};
const DEEP: Flag = Flag {
    long: "deep",
    takes_value: false,
};
const PRESET: Flag = Flag {
    long: "preset",
    takes_value: true,
};
const PROCEDURE: Flag = Flag {
    long: "procedure",
    takes_value: true,
};
const TASK: Flag = Flag {
    long: "task",
    takes_value: true,
};
const ON_EXISTING: Flag = Flag {
    long: "on-existing",
    takes_value: true,
};
const SUPERSEDE_REASON: Flag = Flag {
    long: "supersede-reason",
    takes_value: true,
};
const PROGRESS_SUMMARY: Flag = Flag {
    long: "progress-summary",
    takes_value: true,
};
const DRY_RUN: Flag = Flag {
    long: "dry-run",
    takes_value: false,
};
const CONTEXT_REF: Flag = Flag {
    long: "context-ref",
    takes_value: true,
};
const VERBOSE: Flag = Flag {
    long: "verbose",
    takes_value: false,
};
const HISTORY_BEFORE: Flag = Flag {
    long: "history-before",
    takes_value: true,
};
const COMPACT: Flag = Flag {
    long: "compact",
    takes_value: false,
};
const SOURCE: Flag = Flag {
    long: "source",
    takes_value: true,
};
const PAGE_TOKEN: Flag = Flag {
    long: "page-token",
    takes_value: true,
};
const REASON: Flag = Flag {
    long: "reason",
    takes_value: true,
};
const TO: Flag = Flag {
    long: "to",
    takes_value: true,
};
const ALL: Flag = Flag {
    long: "all",
    takes_value: false,
};
const FORCE: Flag = Flag {
    long: "force",
    takes_value: false,
};
const STDIN: Flag = Flag {
    long: "stdin",
    takes_value: false,
};
const IGNORE_MISSING: Flag = Flag {
    long: "ignore-missing",
    takes_value: false,
};
const REFERENCE: Flag = Flag {
    long: "reference",
    takes_value: true,
};
const SUMMARY: Flag = Flag {
    long: "summary",
    takes_value: true,
};
const DIGEST: Flag = Flag {
    long: "digest",
    takes_value: true,
};
const EXPECT_PROCEDURE_DIGEST: Flag = Flag {
    long: "expect-procedure-digest",
    takes_value: true,
};
const SIZE: Flag = Flag {
    long: "size",
    takes_value: true,
};
const MEDIA_TYPE: Flag = Flag {
    long: "media-type",
    takes_value: true,
};
const GOAL: Flag = Flag {
    long: "goal",
    takes_value: true,
};
const CRITERION: Flag = Flag {
    long: "criterion",
    takes_value: true,
};
const ACTOR: Flag = Flag {
    long: "actor",
    takes_value: true,
};
const OPTION: Flag = Flag {
    long: "option",
    takes_value: true,
};
const REWORK_TO: Flag = Flag {
    long: "rework-to",
    takes_value: true,
};
const REACTIVATE: Flag = Flag {
    long: "reactivate",
    takes_value: false,
};
const STATUS: Flag = Flag {
    long: "status",
    takes_value: true,
};
const EVIDENCE: Flag = Flag {
    long: "evidence",
    takes_value: true,
};
const ITEM: Flag = Flag {
    long: "item",
    takes_value: true,
};
const WITH_OBSERVATION: Flag = Flag {
    long: "with-observation",
    takes_value: false,
};

const DISPLAY_FLAGS: &[&Flag] = &[&JSON, &NO_COLOR, &QUIET, &CONTRACT_GENERATION];
const DIRECT_READ_FLAGS: &[&Flag] = &[
    &JSON,
    &WORKSPACE,
    &WORKTREE,
    &TIMEOUT,
    &NO_COLOR,
    &QUIET,
    &CONTRACT_GENERATION,
];
const COMPLETE_FLAGS: &[&Flag] = &[
    &JSON,
    &WORKSPACE,
    &WORKTREE,
    &TIMEOUT,
    &NO_COLOR,
    &QUIET,
    &CONTRACT_GENERATION,
    &IDEMPOTENCY_KEY,
    &IF_WORKSPACE_UUID,
    &IF_SESSION_ID,
    &IF_SESSION_REVISION,
    &IF_ATTEMPT,
    &WITH_OBSERVATION,
];
const ITEM_MUTATION_FLAGS: &[&Flag] = &[
    &JSON,
    &WORKSPACE,
    &WORKTREE,
    &TIMEOUT,
    &NO_COLOR,
    &QUIET,
    &CONTRACT_GENERATION,
    &IDEMPOTENCY_KEY,
    &IF_WORKSPACE_UUID,
    &IF_SESSION_ID,
    &IF_ATTEMPT,
    &IF_ITEM_REVISION,
];
const RECORD_FLAGS: &[&Flag] = &[
    &JSON,
    &WORKSPACE,
    &WORKTREE,
    &TIMEOUT,
    &NO_COLOR,
    &QUIET,
    &CONTRACT_GENERATION,
    &STDIN,
    &WITH_OBSERVATION,
];
const START_FLAGS: &[&Flag] = &[
    &JSON,
    &WORKSPACE,
    &WORKTREE,
    &TIMEOUT,
    &NO_COLOR,
    &QUIET,
    &CONTRACT_GENERATION,
    &IDEMPOTENCY_KEY,
    &IF_WORKSPACE_UUID,
    &IF_SESSION_ID,
    &IF_SESSION_REVISION,
    &PRESET,
    &PROCEDURE,
    &EXPECT_PROCEDURE_DIGEST,
    &TASK,
    &ON_EXISTING,
    &SUPERSEDE_REASON,
    &ACTOR,
    &PROGRESS_SUMMARY,
    &DRY_RUN,
    &CONTEXT_REF,
    &YES,
    &WITH_OBSERVATION,
];
const RESET_FLAGS: &[&Flag] = &[
    &JSON,
    &WORKSPACE,
    &WORKTREE,
    &TIMEOUT,
    &NO_COLOR,
    &QUIET,
    &CONTRACT_GENERATION,
    &IDEMPOTENCY_KEY,
    &IF_WORKSPACE_UUID,
    &IF_SESSION_ID,
    &IF_SESSION_REVISION,
    &ALL,
    &FORCE,
    &PROGRESS_SUMMARY,
    &DRY_RUN,
    &YES,
];

/// Executable completion routes retain their flags, static values and dynamic candidate kinds.
/// Help topics additionally use the shared command tree and topic definitions in grammar.
const ROUTES: &[Route] = &[
    Route {
        words: "help",
        flags: DISPLAY_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "version",
        flags: &[
            &JSON,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDENTITY,
            &READ_SCHEMAS,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "completions",
        flags: DISPLAY_FLAGS,
        values: "bash zsh fish",
        dynamic: None,
    },
    Route {
        words: "procedure validate",
        flags: &[
            &JSON,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &WARNINGS_AS_ERRORS,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "procedure show",
        flags: &[&JSON, &NO_COLOR, &QUIET, &CONTRACT_GENERATION, &CANONICAL],
        values: "",
        dynamic: None,
    },
    Route {
        words: "procedure format",
        flags: &[
            &JSON,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &CHECK,
            &WRITE,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "procedure vet",
        flags: DISPLAY_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "procedure graph",
        flags: &[&JSON, &NO_COLOR, &QUIET, &CONTRACT_GENERATION, &FORMAT],
        values: "json mermaid puml dot",
        dynamic: None,
    },
    Route {
        words: "procedure preview",
        flags: DISPLAY_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "procedure lint",
        flags: &[
            &JSON,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &WARNINGS_AS_ERRORS,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "procedure check",
        flags: &[
            &JSON,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &WARNINGS_AS_ERRORS,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "procedure scaffold",
        flags: &[&JSON, &NO_COLOR, &QUIET, &CONTRACT_GENERATION, &TEMPLATE],
        values: "minimal",
        dynamic: None,
    },
    Route {
        words: "preset list",
        flags: DISPLAY_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "preset show",
        flags: DISPLAY_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "preset explain",
        flags: DISPLAY_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "init",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &REPAIR,
            &WORKSPACE_KIND,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "doctor",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &DEEP,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "workspace show",
        flags: DIRECT_READ_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "workspace repair",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "workspace remove",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &FORCE,
            &YES,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "start",
        flags: START_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "begin",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &IF_SESSION_REVISION,
            &GOAL,
            &CRITERION,
            &ACTOR,
            &WITH_OBSERVATION,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "status",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &VERBOSE,
            &HISTORY_BEFORE,
            &COMPACT,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "next",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "observe",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "context show",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &SESSION,
            &ARCHIVED,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "evidence read",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &SOURCE,
            &ITEM,
            &PAGE_TOKEN,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "delegation package",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "delegation accept",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &STDIN,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "delegation receipt",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IF_WORKSPACE_UUID,
            &SESSION,
            &ATTEMPT,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "complete",
        flags: COMPLETE_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "decide",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &IF_SESSION_REVISION,
            &IF_ATTEMPT,
            &IF_GOAL_REVISION,
            &OPTION,
            &REASON,
            &ACTOR,
            &WITH_OBSERVATION,
        ],
        values: "",
        dynamic: Some("decision-options"),
    },
    Route {
        words: "rework",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &IF_SESSION_REVISION,
            &IF_ATTEMPT,
            &TO,
            &REASON,
            &ACTOR,
        ],
        values: "",
        dynamic: Some("rework-targets"),
    },
    Route {
        words: "goal define",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &IF_SESSION_REVISION,
            &GOAL,
            &CRITERION,
            &ACTOR,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "goal revise",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &IF_SESSION_REVISION,
            &IF_ATTEMPT,
            &IF_GOAL_REVISION,
            &GOAL,
            &CRITERION,
            &REWORK_TO,
            &REASON,
            &ACTOR,
            &REACTIVATE,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "goal assess-criterion",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &IF_SESSION_REVISION,
            &IF_ATTEMPT,
            &IF_GOAL_REVISION,
            &STATUS,
            &REASON,
            &EVIDENCE,
            &ITEM,
            &ACTOR,
        ],
        values: "satisfied unsatisfied not_applicable",
        dynamic: Some("goal-assessment"),
    },
    Route {
        words: "goal assess-criteria",
        flags: RECORD_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "skip",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &IF_SESSION_REVISION,
            &IF_ATTEMPT,
            &REASON,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "retry",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &IF_SESSION_REVISION,
            &IF_ATTEMPT,
            &REASON,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "block",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &IF_SESSION_REVISION,
            &IF_ATTEMPT,
            &REASON,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "unblock",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &IF_SESSION_REVISION,
            &IF_ATTEMPT,
            &ALL,
        ],
        values: "",
        dynamic: Some("blockers"),
    },
    Route {
        words: "cancel",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &IF_SESSION_REVISION,
            &IF_ATTEMPT,
            &REASON,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "disposition handed-off",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &IF_SESSION_REVISION,
            &SUMMARY,
            &REFERENCE,
            &ACTOR,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "disposition not-required",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &IF_SESSION_REVISION,
            &REASON,
            &ACTOR,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "archive",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &IF_SESSION_REVISION,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "archive list",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IF_WORKSPACE_UUID,
            &LIMIT,
            &PAGE_TOKEN,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "archive show",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IF_WORKSPACE_UUID,
            &SESSION_ID,
            &VERBOSE,
            &HISTORY_BEFORE,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "archive purge",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_REVISION,
            &SESSION_ID,
            &YES,
        ],
        values: "",
        dynamic: None,
    },
    Route {
        words: "reset",
        flags: RESET_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "check",
        flags: ITEM_MUTATION_FLAGS,
        values: "",
        dynamic: Some("items"),
    },
    Route {
        words: "uncheck",
        flags: ITEM_MUTATION_FLAGS,
        values: "",
        dynamic: Some("items"),
    },
    Route {
        words: "set",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &IF_ATTEMPT,
            &IF_ITEM_REVISION,
            &STDIN,
        ],
        values: "",
        dynamic: Some("items"),
    },
    Route {
        words: "add",
        flags: ITEM_MUTATION_FLAGS,
        values: "",
        dynamic: Some("items"),
    },
    Route {
        words: "remove",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &IF_ATTEMPT,
            &IF_ITEM_REVISION,
            &IGNORE_MISSING,
        ],
        values: "",
        dynamic: Some("items"),
    },
    Route {
        words: "attach",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
            &IF_WORKSPACE_UUID,
            &IF_SESSION_ID,
            &IF_ATTEMPT,
            &IF_ITEM_REVISION,
            &REFERENCE,
            &DIGEST,
            &SIZE,
            &MEDIA_TYPE,
        ],
        values: "",
        dynamic: Some("items"),
    },
    Route {
        words: "clear",
        flags: ITEM_MUTATION_FLAGS,
        values: "",
        dynamic: Some("items"),
    },
    Route {
        words: "record",
        flags: RECORD_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "group activate",
        flags: DIRECT_READ_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "group replan",
        flags: DIRECT_READ_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "group return",
        flags: DIRECT_READ_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "group list",
        flags: DIRECT_READ_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "group show",
        flags: DIRECT_READ_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "group prior-work",
        flags: DIRECT_READ_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "history dag",
        flags: DIRECT_READ_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "history attempts",
        flags: DIRECT_READ_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "history blockers",
        flags: DIRECT_READ_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "history item",
        flags: DIRECT_READ_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "history goal-revisions",
        flags: DIRECT_READ_FLAGS,
        values: "",
        dynamic: None,
    },
    Route {
        words: "integration show",
        flags: &[
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
        ],
        values: "dolgorae",
        dynamic: None,
    },
    Route {
        words: "outcome lookup",
        flags: &[
            &IF_WORKSPACE_UUID,
            &JSON,
            &WORKSPACE,
            &WORKTREE,
            &TIMEOUT,
            &NO_COLOR,
            &QUIET,
            &CONTRACT_GENERATION,
            &IDEMPOTENCY_KEY,
        ],
        values: "",
        dynamic: None,
    },
];

fn roots() -> Vec<&'static str> {
    let mut roots = Vec::new();
    for route in ROUTES {
        let root = route
            .words
            .split_once(' ')
            .map_or(route.words, |(root, _)| root);
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    roots
}

fn children(parent: &str) -> Vec<&'static str> {
    let mut children = Vec::new();
    for route in ROUTES {
        let Some(suffix) = route
            .words
            .strip_prefix(parent)
            .and_then(|suffix| suffix.strip_prefix(' '))
        else {
            continue;
        };
        let child = suffix.split_once(' ').map_or(suffix, |(child, _)| child);
        if !children.contains(&child) {
            children.push(child);
        }
    }
    children
}

fn parents() -> Vec<&'static str> {
    let mut parents = Vec::new();
    for route in ROUTES {
        for (index, byte) in route.words.bytes().enumerate() {
            if byte == b' ' {
                let parent = &route.words[..index];
                if !parents.contains(&parent) {
                    parents.push(parent);
                }
            }
        }
    }
    parents
}

fn shared_flags() -> Vec<&'static Flag> {
    ROUTES[0]
        .flags
        .iter()
        .copied()
        .filter(|flag| ROUTES.iter().all(|route| route.flags.contains(flag)))
        .collect()
}

fn static_candidates(route: &Route) -> Vec<String> {
    route_flags(route)
        .into_iter()
        .map(|flag| format!("--{}", flag.long))
        .chain(route_values(route))
        .collect()
}

fn route_flags(route: &Route) -> Vec<&'static Flag> {
    let mut flags = route.flags.to_vec();
    match route.words {
        "begin"
        | "complete"
        | "decide"
        | "rework"
        | "retry"
        | "skip"
        | "cancel"
        | "block"
        | "unblock"
        | "goal define"
        | "goal revise"
        | "goal assess-criterion"
        | "check"
        | "uncheck"
        | "set"
        | "add"
        | "remove"
        | "attach"
        | "clear" => {
            flags.push(&IF_CURSOR);
        }
        "group activate" | "group replan" => flags.push(&STDIN),
        "group return" => flags.extend([&IF_WORKSPACE_UUID, &IF_CURSOR, &IDEMPOTENCY_KEY]),
        "group list"
        | "group show"
        | "group prior-work"
        | "history dag"
        | "history attempts"
        | "history blockers"
        | "history item"
        | "history goal-revisions" => {
            flags.extend([&IF_WORKSPACE_UUID, &SESSION, &ARCHIVED, &LIMIT, &PAGE_TOKEN]);
            let selectors: &[&Flag] = match route.words {
                "group show" => &[&EXECUTION],
                "group prior-work" => &[&EXECUTION, &DEFINITION_DIGEST],
                "history dag" | "history attempts" => &[&DEFINITION_DIGEST, &GROUP_EXECUTION],
                "history blockers" => &[&ATTEMPT],
                "history item" => &[&ATTEMPT, &ITEM],
                _ => &[],
            };
            flags.extend(selectors);
        }
        _ => {}
    }
    flags
}

fn route_values(route: &Route) -> Vec<String> {
    if matches!(route.words, "preset show" | "preset explain" | "start") {
        return podway_presets::list_v3()
            .iter()
            .map(|preset| preset.metadata.id.to_owned())
            .collect();
    }
    route.values.split_whitespace().map(str::to_owned).collect()
}

fn help_candidates() -> BTreeMap<String, BTreeSet<String>> {
    let mut candidates = BTreeMap::<String, BTreeSet<String>>::new();
    for topic in super::grammar::help_completion_topics() {
        let mut parent = "help".to_owned();
        for word in topic.split_whitespace() {
            candidates
                .entry(parent.clone())
                .or_default()
                .insert(word.to_owned());
            let _ = write!(parent, " {word}");
        }
    }
    candidates
        .entry("help".to_owned())
        .or_default()
        .extend(DISPLAY_FLAGS.iter().map(|flag| format!("--{}", flag.long)));
    candidates
}

fn write_global_option_skip(script: &mut String, fish: bool) {
    // Only global options can surround help words. Their values are not topics.
    if fish {
        script.push_str("    if test $literal -eq 0\n      switch \"$word\"\n        case --; set literal 1; continue\n");
    } else {
        script.push_str("    if [[ $literal -eq 0 ]]; then\n      case \"$word\" in\n        --) literal=1; continue ;;\n");
    }
    for (long, takes_value) in super::grammar::help_completion_globals() {
        if fish {
            let _ = writeln!(
                script,
                "        case --{long}; {}continue\n        case '--{long}=*'; continue",
                if takes_value {
                    "set expecting_worktree 1; "
                } else {
                    ""
                }
            );
        } else {
            let _ = writeln!(
                script,
                "        --{long}) {}continue ;;\n        --{long}=*) continue ;;",
                if takes_value {
                    "expecting_worktree=1; "
                } else {
                    ""
                }
            );
        }
    }
    if fish {
        script.push_str("      end\n    end\n");
    } else {
        script.push_str("      esac\n    fi\n");
    }
}

fn write_help_value_guard(script: &mut String, shell: Shell) {
    let valued = super::grammar::help_completion_globals()
        .into_iter()
        .filter(|(_, takes_value)| *takes_value)
        .map(|(long, _)| format!("--{long}=*"))
        .collect::<Vec<_>>();
    if shell == Shell::Fish {
        script.push_str("  switch \"$root\"\n    case help 'help *'\n      if test $expecting_worktree -eq 1\n        echo help-option-value\n        return\n      end\n      if test $literal -eq 0\n        set -l current (commandline -ct)\n        switch \"$current\"\n");
        let patterns = valued
            .iter()
            .map(|pattern| format!("'{pattern}'"))
            .collect::<Vec<_>>()
            .join(" ");
        let _ = writeln!(
            script,
            "          case {patterns}\n            echo help-option-value\n            return"
        );
        script.push_str("        end\n      end\n  end\n");
    } else {
        let current = if shell == Shell::Bash {
            "${COMP_WORDS[COMP_CWORD]}"
        } else {
            "${words[CURRENT]}"
        };
        script.push_str("  case \"$root\" in\n    help|\"help \"*)\n      if [[ $expecting_worktree -eq 1 ]]; then\n        printf '%s\\n' help-option-value\n        return\n      fi\n      if [[ $literal -eq 0 ]]; then\n");
        let _ = writeln!(
            script,
            "        case \"{current}\" in\n          {}) printf '%s\\n' help-option-value; return ;;\n        esac",
            valued.join("|")
        );
        script.push_str("      fi\n      ;;\n  esac\n");
    }
}

fn bash_script() -> String {
    let mut script = String::from("# podway bash completion (generated from ROUTES)\n");
    script.push_str("_podway_dynamic() {\n  local kind=$1 target=\"\" flag=\"\" index word\n  for ((index = 1; index < COMP_CWORD; ++index)); do\n    word=${COMP_WORDS[index]}\n    case \"$word\" in\n      --workspace) ((++index)); flag=--workspace; target=${COMP_WORDS[index]} ;;\n      --workspace=*) flag=--workspace; target=${word#--workspace=} ;;\n      --worktree) ((++index)); flag=--worktree; target=${COMP_WORDS[index]} ;;\n      --worktree=*) flag=--worktree; target=${word#--worktree=} ;;\n    esac\n  done\n  local -a workspace=()\n  [[ -n \"$target\" ]] && workspace=(\"$flag\" \"$target\")\n  command podway \"${workspace[@]}\" __complete \"$kind\" 2>/dev/null\n}\n");
    script.push_str(
        "_podway_route() {\n  local word root=\"\" index expecting_worktree=0 literal=0\n",
    );
    // Bash may split '=' into its own word. Map from the cursor backwards so
    // earlier commands cannot supply a matching option, and keep literal '=' values.
    script.push_str("  local -a attached_equals=()\n  if [[ ${1:-} == help-equals ]]; then\n    local LC_ALL=C\n    local raw=\"${COMP_LINE:0:COMP_POINT}\" before after current=\"${COMP_WORDS[COMP_CWORD]}\"\n    while [[ -n $current && $raw != *\"$current\" ]]; do current=${current%?}; done\n    raw=${raw%\"$current\"}\n    for ((index = COMP_CWORD - 1; index >= 0; --index)); do\n      word=${COMP_WORDS[index]}\n      before=${raw%\"$word\"*}\n      after=${raw#\"$before$word\"}\n      if [[ $word == = && $raw != \"$before\" && $after != [[:space:]]* ]]; then\n        attached_equals[index]=1\n      fi\n      raw=$before\n    done\n  fi\n");
    script.push_str("  for ((index = 1; index < COMP_CWORD; ++index)); do\n");
    script.push_str("    word=${COMP_WORDS[index]}\n");
    script.push_str("    if [[ $expecting_worktree -eq 1 ]]; then\n      if [[ ${1:-} == help-equals ]]; then\n        if [[ ${attached_equals[index]:-} == 1 ]]; then continue; fi\n      elif [[ $root == help* && $word == = ]]; then continue\n      fi\n      expecting_worktree=0\n      continue\n    fi\n");
    write_global_option_skip(&mut script, false);
    script.push_str("    if [[ -z \"$root\" ]]; then\n      case \"$word\" in\n");
    for root in roots() {
        let _ = writeln!(script, "        {root}) root={root} ;;");
    }
    script.push_str("      esac\n      continue\n    fi\n");
    script.push_str(
        "    case \"$root\" in\n      help|\"help \"*) root=\"$root $word\"; continue ;;\n",
    );
    for parent in parents() {
        let children = children(parent).join("|");
        let _ = writeln!(
            script,
            "      \"{parent}\") case \"$word\" in {children}) root=\"$root $word\"; continue ;; esac ;;"
        );
    }
    script.push_str("    esac\n  done\n");
    write_help_value_guard(&mut script, Shell::Bash);
    script.push_str("  printf '%s\\n' \"${root:-root}\"\n}\n");
    script.push_str("_podway_candidates() {\n  case \"$1\" in\n");
    let root_candidates = roots()
        .into_iter()
        .map(str::to_owned)
        .chain(
            shared_flags()
                .into_iter()
                .map(|flag| format!("--{}", flag.long)),
        )
        .collect::<Vec<_>>();
    write_bash_candidates(&mut script, "root", &root_candidates, None);
    for parent in parents() {
        let children = children(parent)
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        write_bash_candidates(&mut script, parent, &children, None);
    }
    for (parent, values) in help_candidates() {
        write_bash_candidates(
            &mut script,
            &parent,
            &values.into_iter().collect::<Vec<_>>(),
            None,
        );
    }
    for route in ROUTES.iter().filter(|route| route.words != "help") {
        write_bash_candidates(
            &mut script,
            route.words,
            &static_candidates(route),
            route.dynamic,
        );
    }
    script.push_str("  esac\n}\n");
    script.push_str("_podway() {\n  local cur=\"${COMP_WORDS[COMP_CWORD]}\" route\n");
    // Use the raw-word normalization only for help; executable routing stays unchanged.
    script.push_str("  route=$(_podway_route help-equals)\n  case \"$route\" in\n    help|\"help \"*|help-option-value) ;;\n    *) route=$(_podway_route) ;;\n  esac\n");
    script.push_str(
        "  COMPREPLY=( $(compgen -W \"$(_podway_candidates \"$route\")\" -- \"$cur\") )\n}\n",
    );
    script.push_str("complete -F _podway podway\n");
    script
}

fn write_bash_candidates(
    script: &mut String,
    route: &str,
    candidates: &[String],
    dynamic: Option<&str>,
) {
    let _ = writeln!(script, "    \"{route}\")");
    if route == "init" {
        script.push_str(
            "      if [[ ${COMP_WORDS[COMP_CWORD-1]} == --workspace-kind ]]; then printf '%s\\n' git_worktree directory; return; fi\n",
        );
    }
    if !candidates.is_empty() {
        let _ = writeln!(script, "      printf '%s\\n' {}", candidates.join(" "));
    }
    write_bash_dynamic(script, dynamic);
    script.push_str("      ;;\n");
}

fn write_bash_dynamic(script: &mut String, dynamic: Option<&str>) {
    match dynamic {
        Some("decision-options") => script.push_str(
            "      [[ ${COMP_WORDS[COMP_CWORD-1]} == --option ]] && _podway_dynamic options\n",
        ),
        Some("rework-targets") => script.push_str(
            "      [[ ${COMP_WORDS[COMP_CWORD-1]} == --to ]] && _podway_dynamic rework-targets\n",
        ),
        Some("goal-assessment") => script.push_str(
            "      case ${COMP_WORDS[COMP_CWORD-1]} in\n        --evidence) _podway_dynamic evidence-sources ;;\n        --item) _podway_dynamic item-values ;;\n        *) _podway_dynamic goal-criteria ;;\n      esac\n",
        ),
        Some(kind) => {
            let _ = writeln!(script, "      _podway_dynamic {kind}");
        }
        None => {}
    }
}

fn zsh_script() -> String {
    let mut script = String::from("#compdef podway\n# Generated from ROUTES.\n");
    script.push_str("_podway_dynamic() {\n  local kind=$1 target=\"\" flag=\"\" index word\n  for ((index = 2; index < CURRENT; ++index)); do\n    word=$words[index]\n    case \"$word\" in\n      --workspace) ((++index)); flag=--workspace; target=$words[index] ;;\n      --workspace=*) flag=--workspace; target=${word#--workspace=} ;;\n      --worktree) ((++index)); flag=--worktree; target=$words[index] ;;\n      --worktree=*) flag=--worktree; target=${word#--worktree=} ;;\n    esac\n  done\n  local -a workspace=()\n  [[ -n \"$target\" ]] && workspace=(\"$flag\" \"$target\")\n  command podway \"${workspace[@]}\" __complete \"$kind\" 2>/dev/null\n}\n");
    script.push_str(
        "_podway_route() {\n  local word root=\"\" index expecting_worktree=0 literal=0\n",
    );
    script.push_str("  for ((index = 2; index < CURRENT; ++index)); do\n");
    script.push_str("    word=$words[index]\n");
    script.push_str("    if [[ $expecting_worktree -eq 1 ]]; then\n      expecting_worktree=0\n      continue\n    fi\n");
    write_global_option_skip(&mut script, false);
    script.push_str("    if [[ -z \"$root\" ]]; then\n      case \"$word\" in\n");
    for root in roots() {
        let _ = writeln!(script, "        {root}) root={root} ;;");
    }
    script.push_str("      esac\n      continue\n    fi\n");
    script.push_str(
        "    case \"$root\" in\n      help|\"help \"*) root=\"$root $word\"; continue ;;\n",
    );
    for parent in parents() {
        let children = children(parent).join("|");
        let _ = writeln!(
            script,
            "      \"{parent}\") case \"$word\" in {children}) root=\"$root $word\"; continue ;; esac ;;"
        );
    }
    script.push_str("    esac\n  done\n");
    write_help_value_guard(&mut script, Shell::Zsh);
    script.push_str("  print -r -- \"${root:-root}\"\n}\n");
    script.push_str("_podway_candidates() {\n  case \"$1\" in\n");
    let root_candidates = roots()
        .into_iter()
        .map(str::to_owned)
        .chain(
            shared_flags()
                .into_iter()
                .map(|flag| format!("--{}", flag.long)),
        )
        .collect::<Vec<_>>();
    write_zsh_candidates(&mut script, "root", &root_candidates, None);
    for parent in parents() {
        let children = children(parent)
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        write_zsh_candidates(&mut script, parent, &children, None);
    }
    for (parent, values) in help_candidates() {
        write_zsh_candidates(
            &mut script,
            &parent,
            &values.into_iter().collect::<Vec<_>>(),
            None,
        );
    }
    for route in ROUTES.iter().filter(|route| route.words != "help") {
        write_zsh_candidates(
            &mut script,
            route.words,
            &static_candidates(route),
            route.dynamic,
        );
    }
    script.push_str("  esac\n}\n");
    script.push_str("_podway() {\n  local route\n  local -a candidates\n");
    script.push_str("  route=$(_podway_route)\n");
    script.push_str("  candidates=(\"${(@f)$(_podway_candidates \"$route\")}\")\n");
    script.push_str("  compadd -- $candidates\n}\ncompdef _podway podway\n");
    script
}

fn write_zsh_candidates(
    script: &mut String,
    route: &str,
    candidates: &[String],
    dynamic: Option<&str>,
) {
    let _ = writeln!(script, "    \"{route}\")");
    if route == "init" {
        script.push_str(
            "      if [[ $words[CURRENT-1] == --workspace-kind ]]; then print -rl -- git_worktree directory; return; fi\n",
        );
    }
    if !candidates.is_empty() {
        let _ = writeln!(script, "      print -rl -- {}", candidates.join(" "));
    }
    write_zsh_dynamic(script, dynamic);
    script.push_str("      ;;\n");
}

fn write_zsh_dynamic(script: &mut String, dynamic: Option<&str>) {
    match dynamic {
        Some("decision-options") => script.push_str(
            "      [[ $words[CURRENT-1] == --option ]] && _podway_dynamic options\n",
        ),
        Some("rework-targets") => script.push_str(
            "      [[ $words[CURRENT-1] == --to ]] && _podway_dynamic rework-targets\n",
        ),
        Some("goal-assessment") => script.push_str(
            "      case $words[CURRENT-1] in\n        --evidence) _podway_dynamic evidence-sources ;;\n        --item) _podway_dynamic item-values ;;\n        *) _podway_dynamic goal-criteria ;;\n      esac\n",
        ),
        Some(kind) => {
            let _ = writeln!(script, "      _podway_dynamic {kind}");
        }
        None => {}
    }
}

fn fish_script() -> String {
    let mut script = String::from("# podway fish completion (generated from ROUTES)\n");
    script.push_str("function __podway_dynamic\n  set -l target\n  set -l flag\n  set -l expecting_target 0\n  for word in (commandline -opc)\n    if test $expecting_target -eq 1\n      set target \"$word\"\n      set expecting_target 0\n      continue\n    end\n    switch \"$word\"\n      case --workspace\n        set flag --workspace\n        set expecting_target 1\n      case '--workspace=*'\n        set flag --workspace\n        set target (string replace -- '--workspace=' '' \"$word\")\n      case --worktree\n        set flag --worktree\n        set expecting_target 1\n      case '--worktree=*'\n        set flag --worktree\n        set target (string replace -- '--worktree=' '' \"$word\")\n    end\n  end\n  set -l workspace\n  if test -n \"$target\"; set workspace $flag \"$target\"; end\n  command podway $workspace __complete $argv 2>/dev/null\nend\n");
    script.push_str("function __podway_route\n  set -l root\n  set -l expecting_worktree 0\n  set -l literal 0\n");
    script.push_str("  set -l words (commandline -opc)\n  for word in $words[2..-1]\n    if test $expecting_worktree -eq 1\n      set expecting_worktree 0\n      continue\n    end\n");
    write_global_option_skip(&mut script, true);
    script.push_str("    if test -z \"$root\"\n      switch \"$word\"\n");
    for root in roots() {
        let _ = writeln!(script, "        case {root}; set root {root}");
    }
    script.push_str("      end\n      continue\n    end\n");
    script.push_str(
        "    switch \"$root\"\n      case help 'help *'; set root \"$root $word\"; continue\n",
    );
    for parent in parents() {
        let children = children(parent).join(" ");
        let _ = writeln!(
            script,
            "      case \"{parent}\"\n        switch \"$word\"\n          case {children}; set root \"$root $word\"; continue\n        end"
        );
    }
    script.push_str("    end\n  end\n");
    write_help_value_guard(&mut script, Shell::Fish);
    script.push_str(
        "  if test -n \"$root\"\n    echo \"$root\"\n  else\n    echo root\n  end\nend\n",
    );
    script.push_str("function __podway_route_is\n  test (__podway_route) = \"$argv[1]\"\nend\n");
    script.push_str("complete -c podway -f\n");
    let roots = roots().join(" ");
    let _ = writeln!(
        script,
        "complete -c podway -n '__podway_route_is root' -a '{roots}'"
    );
    for flag in shared_flags() {
        write_fish_flag(&mut script, "root", flag, None, None);
    }
    for parent in parents() {
        let children = children(parent).join(" ");
        let _ = writeln!(
            script,
            "complete -c podway -n '__podway_route_is \"{parent}\"' -a '{children}'"
        );
    }
    for (parent, values) in help_candidates() {
        let _ = writeln!(
            script,
            "complete -c podway -n '__podway_route_is \"{parent}\"' -a '{}'",
            values.into_iter().collect::<Vec<_>>().join(" ")
        );
    }
    for route in ROUTES {
        for flag in route_flags(route) {
            write_fish_flag(
                &mut script,
                route.words,
                flag,
                contextual_flag_dynamic(route.words, flag.long),
                contextual_flag_static_values(route.words, flag.long),
            );
        }
        let values = route_values(route).join(" ");
        if !values.is_empty() {
            let _ = writeln!(
                script,
                "complete -c podway -n '__podway_route_is \"{}\"' -a '{}'",
                route.words, values
            );
        }
        if let Some(kind) = route.dynamic {
            if kind == "goal-assessment" {
                let _ = writeln!(
                    script,
                    "complete -c podway -n '__podway_route_is \"{}\"' -a '(__podway_dynamic goal-criteria)'",
                    route.words
                );
            } else if !matches!(kind, "decision-options" | "rework-targets") {
                let _ = writeln!(
                    script,
                    "complete -c podway -n '__podway_route_is \"{}\"' -a '(__podway_dynamic {kind})'",
                    route.words
                );
            }
        }
    }
    script
}

fn contextual_flag_dynamic(route: &str, flag: &str) -> Option<&'static str> {
    match (route, flag) {
        ("decide", "option") => Some("options"),
        ("rework", "to") => Some("rework-targets"),
        ("goal assess-criterion", "evidence") => Some("evidence-sources"),
        ("goal assess-criterion", "item") => Some("item-values"),
        _ => None,
    }
}

fn contextual_flag_static_values(route: &str, flag: &str) -> Option<&'static str> {
    match (route, flag) {
        ("init", "workspace-kind") => Some("git_worktree directory"),
        _ => None,
    }
}

fn write_fish_flag(
    script: &mut String,
    route: &str,
    flag: &Flag,
    dynamic: Option<&str>,
    static_values: Option<&str>,
) {
    let _ = write!(
        script,
        "complete -c podway -n '__podway_route_is \"{route}\"' -l {}",
        flag.long
    );
    if flag.takes_value {
        script.push_str(" -r");
    }
    if let Some(kind) = dynamic {
        let _ = write!(script, " -a '(__podway_dynamic {kind})'");
    } else if let Some(values) = static_values {
        let _ = write!(script, " -a '{values}'");
    }
    script.push('\n');
}

#[cfg(test)]
mod tests {
    use super::{IF_WORKSPACE_UUID, ROUTES, Shell, children, help_candidates, parents, roots};

    #[test]
    fn delegation_receipt_completes_the_accepted_workspace_fence() {
        let receipt = ROUTES
            .iter()
            .find(|route| route.words == "delegation receipt")
            .expect("delegation receipt completion route must exist");
        assert!(receipt.flags.contains(&&IF_WORKSPACE_UUID));
    }

    #[test]
    fn integ003_completion_admits_only_query_flags_and_static_name() {
        assert_eq!(children("integration"), vec!["show"]);
        let route = ROUTES
            .iter()
            .find(|route| route.words == "integration show")
            .unwrap();
        assert_eq!(route.values, "dolgorae");
        assert!(route.dynamic.is_none());
        assert_eq!(
            route.flags.iter().map(|flag| flag.long).collect::<Vec<_>>(),
            [
                "json",
                "workspace",
                "worktree",
                "timeout",
                "no-color",
                "quiet",
                "contract-generation"
            ]
        );
        for shell in [Shell::Bash, Shell::Zsh, Shell::Fish] {
            let script = shell.script();
            let offered = match shell {
                Shell::Bash | Shell::Zsh => script
                    .split("\"integration show\")\n")
                    .nth(1)
                    .unwrap()
                    .split(";;")
                    .next()
                    .unwrap()
                    .to_owned(),
                Shell::Fish => script
                    .lines()
                    .filter(|line| line.contains("__podway_route_is \"integration show\""))
                    .collect::<Vec<_>>()
                    .join("\n"),
            };
            for refused in [
                "idempotency-key",
                "if-workspace-uuid",
                "if-session-id",
                "if-session-revision",
                "if-attempt",
                "if-item-revision",
                "if-goal-revision",
                "--yes",
                "--force",
            ] {
                assert!(!offered.contains(refused), "{shell:?}: {offered}");
            }
            assert!(
                offered.contains("contract-generation"),
                "{shell:?}: {offered}"
            );
        }
    }

    #[test]
    fn outcome_lookup_completes_the_workspace_fence() {
        let route = ROUTES
            .iter()
            .find(|route| route.words == "outcome lookup")
            .unwrap();
        assert!(route.flags.contains(&&IF_WORKSPACE_UUID));
        for shell in [Shell::Bash, Shell::Zsh, Shell::Fish] {
            let script = shell.script();
            let offered = match shell {
                Shell::Bash | Shell::Zsh => script
                    .split("\"outcome lookup\")\n")
                    .nth(1)
                    .unwrap()
                    .split(";;")
                    .next()
                    .unwrap()
                    .contains("--if-workspace-uuid"),
                Shell::Fish => script.lines().any(|line| {
                    line.contains("__podway_route_is \"outcome lookup\"")
                        && line.contains("-l if-workspace-uuid")
                }),
            };
            assert!(
                offered,
                "{shell:?} omits the outcome lookup workspace fence"
            );
        }
    }

    #[test]
    fn retired_execution_routes_and_flags_stay_outside_executable_completion_context() {
        assert!(children("daemon").is_empty());
        assert!(children("runtime").is_empty());
        assert!(children("job").is_empty());
        for retired in ["daemon", "runtime", "job"] {
            assert!(!roots().contains(&retired));
        }
        assert!(!children("workspace").contains(&"mode"));
        assert!(help_candidates()["help workspace"].contains("mode"));
        for shell in [Shell::Bash, Shell::Zsh, Shell::Fish] {
            let script = shell.script();
            for retired in [
                "--mode",
                "--dev",
                "--socket",
                "--detach",
                "--wait-for-idle",
                "--after-job",
                "daemon status",
                "job lookup",
            ] {
                assert!(!script.contains(retired), "retired {retired} in {shell:?}");
            }
            assert!(
                script.contains("timeout"),
                "missing retained timeout in {shell:?}"
            );
            assert!(
                script.contains("outcome lookup"),
                "missing direct lookup in {shell:?}"
            );
        }
    }

    #[test]
    fn retained_nested_routes_preserve_every_completion_graph_parent() {
        assert!(!children("workspace").contains(&"mode"));
        assert_eq!(children("outcome"), vec!["lookup"]);
        assert!(parents().contains(&"outcome"));
        for route in ROUTES {
            for (index, byte) in route.words.bytes().enumerate() {
                if byte == b' ' {
                    let parent = &route.words[..index];
                    assert!(parents().contains(&parent));
                    assert!(!children(parent).is_empty());
                }
            }
        }
        for shell in [Shell::Bash, Shell::Zsh, Shell::Fish] {
            let script = shell.script();
            assert!(
                script.contains("outcome lookup"),
                "missing nested direct lookup in {shell:?}"
            );
            let accumulation = match shell {
                Shell::Bash | Shell::Zsh => "root=\"$root $word\"; continue",
                Shell::Fish => "set root \"$root $word\"; continue",
            };
            assert!(
                script.contains(accumulation),
                "missing route accumulation in {shell:?}"
            );
        }
    }

    #[test]
    fn agent003_goal_assess_criteria_completes_record_flags_only() {
        assert!(children("goal").contains(&"assess-criteria"));
        let route = ROUTES
            .iter()
            .find(|route| route.words == "goal assess-criteria")
            .expect("goal assess-criteria route registered");
        assert_eq!(
            route.flags.iter().map(|flag| flag.long).collect::<Vec<_>>(),
            [
                "json",
                "workspace",
                "worktree",
                "timeout",
                "no-color",
                "quiet",
                "contract-generation",
                "stdin",
                "with-observation"
            ]
        );
        assert_eq!(route.values, "");
        assert!(route.dynamic.is_none());
        for shell in [Shell::Bash, Shell::Zsh, Shell::Fish] {
            let script = shell.script();
            assert!(
                script.contains("goal assess-criteria"),
                "missing goal assess-criteria in {shell:?}"
            );
        }
        let offered: Vec<&str> = ROUTES
            .iter()
            .filter(|route| {
                route
                    .flags
                    .iter()
                    .any(|flag| flag.long == "with-observation")
            })
            .map(|route| route.words)
            .collect();
        assert_eq!(
            offered,
            [
                "start",
                "begin",
                "complete",
                "decide",
                "goal assess-criteria",
                "record"
            ]
        );
    }

    #[test]
    fn xrefs004_context_ref_completes_on_start_only() {
        let offered: Vec<&str> = ROUTES
            .iter()
            .filter(|route| route.flags.iter().any(|flag| flag.long == "context-ref"))
            .map(|route| route.words)
            .collect();
        assert_eq!(offered, ["start"]);
        for shell in [Shell::Bash, Shell::Zsh, Shell::Fish] {
            let script = shell.script();
            let flag = match shell {
                Shell::Bash | Shell::Zsh => "--context-ref",
                Shell::Fish => "-l context-ref",
            };
            assert!(script.contains(flag), "{shell:?} omits {flag}");
        }
    }

    #[test]
    fn dirws005_workspace_and_workspace_kind_completions() {
        let workspace_kind_routes: Vec<&str> = ROUTES
            .iter()
            .filter(|route| route.flags.iter().any(|flag| flag.long == "workspace-kind"))
            .map(|route| route.words)
            .collect();
        assert_eq!(workspace_kind_routes, ["init"]);
        for route in ROUTES {
            let has_workspace = route.flags.iter().any(|flag| flag.long == "workspace");
            let has_worktree = route.flags.iter().any(|flag| flag.long == "worktree");
            assert_eq!(
                has_workspace, has_worktree,
                "route `{}` must offer --workspace iff it offers --worktree",
                route.words
            );
        }
        for shell in [Shell::Bash, Shell::Zsh, Shell::Fish] {
            let script = shell.script();
            assert!(
                script.contains("workspace-kind"),
                "{shell:?} omits workspace-kind"
            );
            assert!(
                script.contains("git_worktree directory"),
                "{shell:?} omits workspace-kind values"
            );
            let dynamic_marker = match shell {
                Shell::Bash | Shell::Zsh => "--workspace)",
                Shell::Fish => "case --workspace",
            };
            assert!(
                script.contains(dynamic_marker),
                "{shell:?} omits --workspace dynamic completion extraction"
            );
        }
    }
}
