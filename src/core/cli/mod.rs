use clap::{Parser, Subcommand};

use crate::llm::{Provider, cli_agent::PRESETS};

/// The `aic use <name>` vocabulary: CLI-agent presets first (they win at
/// match time — `aic use claude` is the claude code CLI agent, not the
/// Anthropic API provider), then every registry provider name and alias that
/// doesn't collide with a preset. The single source of truth for both the
/// clap possible values ([`use_values`]) and the completion test that pins
/// them — the shell can never offer a word `aic use` rejects, or hide one it
/// accepts.
pub(crate) fn use_vocabulary() -> Vec<&'static str> {
    let mut words: Vec<&str> = PRESETS.to_vec();
    words.extend(
        Provider::all()
            .iter()
            .flat_map(|p| std::iter::once(p.name()).chain(p.aliases().iter().copied())),
    );
    // Order-preserving dedupe: a provider alias shadowed by a preset (claude)
    // disappears from the vocabulary instead of appearing twice.
    let mut seen = std::collections::HashSet::new();
    words.into_iter().filter(|w| seen.insert(*w)).collect()
}

/// `--hint` value parser: trim, then reject blank input — an empty
/// directive would append a "User directive" block that says nothing, so
/// clap stops it at the edge with a message instead of the Run silently
/// ignoring it. (A trim-only pass is accepted: surrounding whitespace
/// carries no intent.)
fn hint_value(raw: &str) -> Result<String, String> {
    let hint = raw.trim();
    if hint.is_empty() {
        Err("--hint must not be blank".to_string())
    } else {
        Ok(hint.to_string())
    }
}

/// Flat clap possible values so shell completion offers exactly what
/// `aic use` accepts — built from [`use_vocabulary`].
fn use_values() -> clap::builder::PossibleValuesParser {
    clap::builder::PossibleValuesParser::new(
        use_vocabulary()
            .into_iter()
            .map(clap::builder::PossibleValue::new)
            .collect::<Vec<_>>(),
    )
}

#[derive(Parser)]
#[command(
    name = "aic",
    version,
    about = "An AI-powered Rust CLI for generating git commit messages in bulk.\naic[https://github.com/CaicoLeung/aic]",
    // The agent-facing half of the help surface: `aic --help` (what agents
    // invoke) renders long_about + after_long_help below; `-h` keeps the
    // terse `about` above. clap's `wrap_help` feature is off, so these
    // strings print verbatim — hand-wrapped at ~90 columns. Doc comments
    // would collapse paragraphs into single lines; attr strings keep the
    // layout byte-exact.
    long_about = "\
An AI-powered git commit generator: it plans your changes into logical
Batches and lands the commits itself — atomic Conventional Commits
(`type(scope): subject` plus body), drafted by the LLM.

Behavior of the default Run (`aic` with no subcommand):
- Nothing staged: the LLM plans your unstaged hunks into logical Batches;
  aic stages and commits one Conventional Commit per Batch.
- Something staged: exactly one commit for the staged changes.
- aic commits directly — there is no dry-run. The escape hatch is
  `aic undo`, which resets the repo to its pre-Run state.
- Non-interactive by default: no prompts unless `confirm_before_commit`
  or `review_batch_plan` is enabled in the config; those knobs fail fast
  when stdin is not a terminal, instead of hanging.
- Redaction Gate: a Run whose diff looks like a secret (cloud key, token,
  private key block) is refused with the offending file named;
  `--no-redact` sends the diff anyway.",
    after_long_help = "\
FIRST-TIME SETUP (pick a backend once, then just run `aic`):
  aic setup        interactive terminal wizard: API provider, key, model
  aic use claude   non-interactive switch to a CLI-agent backend (claude, codex,
                   pi, opencode, omp, gemini, cursor, windsurf, copilot, trae,
                   qwen) — works on a machine with no config yet
  aic list         show the resolved configuration

CONFIGURATION:
  ~/.config/aic/config.toml is the single source of truth — environment
  variables are deliberately not read (exporting OPENAI_API_KEY does nothing).

EXIT STATUS:
  0   success — commits landed, or a clean tree (nothing to do)
  1   failure or abort — backend or LLM errors, Redaction Gate refusal, decline

EXAMPLES:
  aic                          commit all unstaged changes as planned Batches
  aic --hint \"closes #78\"      steer this Run's grouping and message content
  aic --hint \"breaking change\" mark this Run's commits as breaking
  aic undo                     reset the repo to before the last Run

Docs and source: https://github.com/CaicoLeung/aic
",
    // `--hint` and `--no-redact` are Run-scoped, the only top-level user
    // args; pairing either with a subcommand must error, not silently drop
    // the intent.
    args_conflicts_with_subcommands = true
)]
pub struct Cli {
    /// One-off directive for this Run's commits — e.g. `aic --hint "breaking
    /// change"` or `aic --hint "closes #78"`. Appended to both the batch-plan
    /// and commit-message prompts, so it can steer grouping, type, scope, and
    /// body content. Per-Run intent only; there is deliberately no config
    /// field (a persisted hint would silently stamp every future commit).
    /// Run-scoped: rejected alongside a subcommand, and rejected when blank.
    #[arg(long, value_parser = hint_value)]
    pub hint: Option<String>,

    /// Skip the secrets Redaction Gate for this Run (issue #155): by default
    /// `aic` refuses to send a diff whose content looks like a secret (cloud
    /// keys, tokens, private key blocks) to the LLM, naming the offending
    /// file and pattern kind. This flag proceeds knowingly, sending the diff
    /// as-is. One-off CLI intent only; there is deliberately no config field
    /// — a persisted bypass would silently disable a safety gate for every
    /// future Run. Run-scoped: rejected alongside a subcommand — resolve
    /// carries its own override, `aic resolve --no-redact` (issue #159).
    #[arg(long)]
    pub no_redact: bool,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Interactively configure LLM provider, API key, and model
    #[command(long_about = "\
Interactively configure LLM provider, API key, and model

Full-screen wizard — needs a terminal. For a non-interactive backend
switch use `aic use <cli-agent>`, which needs no wizard.")]
    Setup,
    /// Show current resolved configuration
    List,
    /// Update aic to the latest version
    Update,
    /// Resolve git merge conflicts in the working tree via the LLM
    #[command(long_about = "\
Resolve git merge conflicts in the working tree via the LLM

Merge states only — rebase/am states are detected and refused.

Every proposed per-file resolution is confirmed before it is applied
(`apply <path>? [Y/n]`): in a terminal it reads raw keys (Enter = yes,
any other key = no); when stdin is not a terminal it reads lines —
`y`/`yes` applies, anything else skips, and an empty line or EOF counts
as yes, so scripted callers pipe one answer per file.

The Redaction Gate applies here too: a conflicted file whose content
looks like a secret is refused with the file named, unless `--no-redact`
sends it as-is.")]
    Resolve {
        /// Skip the secrets Redaction Gate for this resolve (issue #159):
        /// by default `aic resolve` refuses to send a conflicted file whose
        /// content looks like a secret (cloud keys, tokens, private key
        /// blocks) to the LLM, naming the offending file and pattern kind.
        /// This flag proceeds knowingly, sending whole-file content as-is.
        /// One-off CLI intent only; there is deliberately no config field —
        /// a persisted bypass would silently disable a safety gate for
        /// every future resolve (ADR 0017 policy, same as the Run's
        /// top-level `--no-redact`).
        #[arg(long)]
        no_redact: bool,
    },
    /// Undo the last commit Run: reset the repo back to where that Run
    /// started, with all its changes back in the working tree (unstaged)
    #[command(long_about = "\
Undo the last commit Run: reset the repo back to where that Run
started, with all its changes back in the working tree (unstaged)

The confirmation names every commit the reset would strip — the Run's
own plus any made after it.

Needs an interactive terminal: the y/n gate refuses a non-terminal stdin
up front (EOF would otherwise count as approval). Scripted equivalent:
`git reset --mixed $(cat .git/aic/undo-run)`.")]
    Undo,
    /// Switch the active backend: an API provider already configured via
    /// `aic setup`, or a CLI agent (claude, codex, pi, opencode, omp, gemini,
    /// cursor, windsurf, copilot, trae, qwen)
    Use {
        /// API provider name/alias (e.g. openai, anthropic, google), or a
        /// CLI agent (claude, codex, pi, opencode, omp, gemini, cursor,
        /// windsurf, copilot, trae, qwen)
        #[arg(value_parser = use_values(), ignore_case = true)]
        provider: String,
    },
    /// Install shell completion script
    #[command(long_about = "\
Install shell completion script

Interactively pick a shell and install its completion (the highlight
defaults to your `$SHELL`):

  aic completion

When stdout is not a terminal no prompt appears: the shell is detected
from `$SHELL`, so scripts and pipes install straight through.")]
    Completion,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::{CommandFactory, Parser};

    /// A blank `--hint` (empty or whitespace-only) is rejected at parse
    /// time — the Run must never append an empty "User directive" block.
    #[test]
    fn blank_hint_is_rejected_at_parse_time() {
        for raw in ["", " \t "] {
            let err = Cli::try_parse_from(["aic", "--hint", raw])
                .err()
                .expect("blank hint must fail to parse");
            assert!(
                err.to_string().contains("--hint must not be blank"),
                "raw {raw:?} got: {err}"
            );
        }
    }

    /// A hint is Run-scoped: pairing it with a subcommand is rejected
    /// instead of silently ignored (`aic --hint "x" undo` would otherwise
    /// swallow the directive).
    #[test]
    fn hint_cannot_be_combined_with_a_subcommand() {
        let err = Cli::try_parse_from(["aic", "--hint", "closes #78", "undo"])
            .err()
            .expect("hint with subcommand must fail to parse");
        assert!(
            err.to_string().contains("cannot be used with"),
            "got: {err}"
        );
    }

    /// A hint is trimmed on the way in, so the directive block carries the
    /// intent only — no stray shell quoting whitespace.
    #[test]
    fn hint_value_trims_surrounding_whitespace() {
        let cli = Cli::try_parse_from(["aic", "--hint", "  closes #78  "]).unwrap();
        assert_eq!(cli.hint.as_deref(), Some("closes #78"));
    }

    /// `--no-redact` is Run-scoped like `--hint`: pairing it with a
    /// subcommand is rejected instead of silently ignored.
    #[test]
    fn no_redact_cannot_be_combined_with_a_subcommand() {
        let err = Cli::try_parse_from(["aic", "--no-redact", "undo"])
            .err()
            .expect("--no-redact with subcommand must fail to parse");
        assert!(
            err.to_string().contains("cannot be used with"),
            "got: {err}"
        );
    }

    /// `--no-redact` parses as a plain flag with no value.
    #[test]
    fn no_redact_parses_as_a_bare_flag() {
        let cli = Cli::try_parse_from(["aic", "--no-redact"]).unwrap();
        assert!(cli.no_redact);
        let cli = Cli::try_parse_from(["aic"]).unwrap();
        assert!(!cli.no_redact);
    }

    /// The resolve subcommand carries its own Run-scoped `--no-redact`
    /// (issue #159): bare flag, off by default, and independent of the
    /// top-level flag (which stays rejected alongside any subcommand).
    #[test]
    fn resolve_no_redact_parses_as_a_bare_flag() {
        let cli = Cli::try_parse_from(["aic", "resolve", "--no-redact"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Resolve { no_redact: true })
        ));
        let cli = Cli::try_parse_from(["aic", "resolve"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Resolve { no_redact: false })
        ));
        // The top-level flag keeps its subcommand exclusion: `aic
        // --no-redact resolve` still fails to parse, so the two escape
        // hatches cannot be combined confusingly.
        assert!(Cli::try_parse_from(["aic", "--no-redact", "resolve"]).is_err());
    }

    /// The `use` vocabulary contract: presets first (they win at match
    /// time), every registry canonical name and alias present, and a
    /// preset-shadowed alias (claude) appearing exactly once — so completion
    /// and clap acceptance can never drift apart (both derive from this).
    #[test]
    fn use_vocabulary_lists_presets_first_and_dedupes_shadowed_aliases() {
        let words = use_vocabulary();
        for (i, preset) in PRESETS.iter().enumerate() {
            assert_eq!(&words[i], preset, "presets must lead the vocabulary");
        }
        for p in Provider::all() {
            assert!(words.contains(&p.name()), "{} missing", p.name());
            for alias in p.aliases() {
                assert!(words.contains(alias), "{alias} missing");
            }
        }
        // The shadowed Anthropic alias: exactly one claude — the CLI agent.
        assert_eq!(
            words.iter().filter(|&&w| w == "claude").count(),
            1,
            "got {words:?}"
        );
        let unique: std::collections::HashSet<&&str> = words.iter().collect();
        assert_eq!(unique.len(), words.len(), "no duplicates: {words:?}");
    }

    /// The agent-facing help contract: `aic --help` (what agents invoke)
    /// must carry everything an agent needs to drive aic without reading
    /// the README — the Run's staged/unstaged semantics, the non-interactive
    /// default and its knobs, the config file as the single source of truth
    /// (env vars deliberately not read), the undo escape hatch, and the
    /// exit codes. Dropping any of it silently degrades every agent
    /// integration, so the strings are pinned here.
    #[test]
    fn long_help_pins_the_agent_contract() {
        let mut cmd = Cli::command();
        let long = cmd.render_long_help().to_string();
        for needle in [
            "one Conventional Commit per Batch",
            "exactly one commit for the staged changes",
            "no dry-run",
            "Non-interactive by default",
            "confirm_before_commit",
            "review_batch_plan",
            "~/.config/aic/config.toml",
            "deliberately not read",
            "EXIT STATUS:",
            "clean tree (nothing to do)",
            "Redaction Gate refusal",
            "aic undo",
        ] {
            assert!(long.contains(needle), "long help must mention {needle:?}");
        }
    }

    /// The short help stays terse: `-h` is for humans in a terminal and must
    /// not carry the agent guide — the long/short split is the whole design
    /// (`--help` for agents, `-h` for everyone else).
    #[test]
    fn short_help_stays_terse_for_humans() {
        let mut cmd = Cli::command();
        let short = cmd.render_help().to_string();
        assert!(
            !short.contains("Non-interactive by default"),
            "-h must not carry the agent guide"
        );
        assert!(
            !short.contains("EXIT STATUS:"),
            "-h must not carry the agent guide"
        );
    }

    /// `aic undo --help` must state the two facts a scripted caller needs:
    /// the interactive-terminal requirement (undo refuses non-TTY stdin up
    /// front) and the plain-git escape hatch the runtime error teaches.
    #[test]
    fn undo_help_pins_the_scripted_escape_hatch() {
        let mut cmd = Cli::command();
        let help = cmd
            .find_subcommand_mut("undo")
            .expect("undo subcommand exists")
            .render_long_help()
            .to_string();
        for needle in [
            "interactive terminal",
            "git reset --mixed $(cat .git/aic/undo-run)",
        ] {
            assert!(help.contains(needle), "undo help must mention {needle:?}");
        }
    }

    /// `aic resolve --help` must state the per-file y/n contract — the
    /// answer channel (stdin lines when not a terminal) and the
    /// EOF-counts-as-yes default — plus the merge-only scope and the
    /// Redaction Gate.
    #[test]
    fn resolve_help_pins_the_prompt_contract() {
        let mut cmd = Cli::command();
        let help = cmd
            .find_subcommand_mut("resolve")
            .expect("resolve subcommand exists")
            .render_long_help()
            .to_string();
        for needle in [
            "Merge states only",
            "empty line or EOF counts",
            "Redaction Gate",
        ] {
            assert!(
                help.contains(needle),
                "resolve help must mention {needle:?}"
            );
        }
    }
}
