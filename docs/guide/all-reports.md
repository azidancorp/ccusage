# All Sources (Default)

![ccusage daily report showing unified token usage and costs across sources](/screenshot.png)

ccusage aggregates every detected supported data source by default. You do not need a special `all` command or flag for the common case.

## Basic Usage

```bash
# Monthly usage across every detected source (default)
ccusage

# Daily usage across every detected source
ccusage daily

# Other unified views
ccusage weekly
ccusage monthly
ccusage session

# All recorded history grouped by project
ccusage projects

# Default monthly report for just the current project
ccusage .
ccusage --project .
```

Directory shortcuts include usage recorded in the selected directory or its subdirectories. See [Project Directory](/guide/cli-options#project-directory) for path handling and explicit report selection.

For project totals across all recorded history and agents, use [Project Usage](/guide/project-reports). The table combines smaller rows into Other; use `ccusage projects --all` to expand them, or `--json` for complete data. `ccusage projects` combines subdirectories under verified Git checkout roots, retains unresolved paths and unknown projects, and sorts by total cost. Use `--by-directory` for directory-level detail.

The `--all` flag is accepted for compatibility, but it is optional because unified views are already the default.

```bash
ccusage daily --all
```

For automation, unified JSON reports can emit several report sections from one load:

```bash
ccusage daily --sections daily,monthly,session --json
ccusage daily --by-agent --json
```

`--sections` accepts `daily`, `weekly`, `monthly`, and `session`. The invoked report section is always included, and table output prints each requested section as a separate table. `--by-agent` adds an `agents` array to daily, weekly, and monthly JSON rows; session rows are already source-specific.

## How Unified Views Work

ccusage detects local usage files from Claude Code, Codex, OpenCode, Amp, Droid, Codebuff, Hermes Agent, pi-agent, Goose, OpenClaw, Kilo, Kimi, Qwen, GitHub Copilot CLI, Gemini CLI, Antigravity, Grok Build CLI, and ZCode. The same daily, weekly, monthly, and session views can run in two modes:

| Mode    | Command example        | What it shows                           |
| ------- | ---------------------- | --------------------------------------- |
| Unified | `ccusage daily`        | Every detected supported source         |
| Focused | `ccusage codex daily`  | One source using the same report shape  |
| Focused | `ccusage claude daily` | One source with source-specific options |

Unified tables include an **Agent** column so you can compare sources in one view. Focused views remove that comparison layer and show the selected source in more detail where applicable.

## Supported Sources


## When to Focus a Source

Use a source namespace when you want source-specific options or when you are debugging one local data format:

```bash
ccusage codex daily --speed fast
ccusage claude daily --mode display
ccusage opencode session --json
ccusage amp monthly --compact
ccusage droid session
ccusage codebuff daily
ccusage pi session --pi-path /path/to/sessions
ccusage openclaw daily --open-claw-path /path/to/openclaw
ccusage kilo session
ccusage qwen daily
ccusage copilot daily --json
ccusage gemini session --json
ccusage grok daily --json
ccusage zcode daily --json
ccusage antigravity daily
```

## Next Steps

- [Daily Usage](/guide/daily-reports) - Calendar-day usage
- [Weekly Usage](/guide/weekly-reports) - Week-by-week usage
- [Monthly Usage](/guide/monthly-reports) - Longer-term usage trends
- [Session Usage](/guide/session-reports) - Per-conversation usage
- [Data Sources](/guide/#data-sources) - Supported local data formats
- [Source Support Q&A](/guide/source-support-qa) - Why some investigated CLIs are not supported
