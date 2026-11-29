# Project Usage

Show all recorded usage grouped by project across every detected supported agent:

```bash
ccusage projects
```

Each project has one row with its path, token counts, and total cost. The table omits the agents column to give project paths more room; JSON output retains `agents`, with optional `agentBreakdowns` through `--by-agent`. The default includes all recorded history and sorts by total cost, highest first. The final total includes every row, including projects folded into **Other projects (N)**.

## Significant Projects

The table keeps a project visible when either its cost or token count reaches **0.1%** of the selected date range's total, or **1%** of the range's last 30 calendar days. Without `--until`, the recent window ends today in the report timezone. This keeps recently active projects visible even when their lifetime share is small.

The current project, rows selected with `--directory`, unknown or restored usage, and projects with missing pricing always remain visible. Remaining projects are combined into **Other projects (N)** at the bottom, preserving their costs, tokens, and model breakdowns in the total.

```bash
# Expand every project row
ccusage projects --all

# JSON always includes every project, without an Other row
ccusage projects --json
```

`--all` affects table visibility only; every detected supported agent is included in either view. `--order` sorts individual projects; Other stays last.

## Project Identity

By default, existing recorded directories are grouped under their current Git repository's checkout root. Usage from different agents and subdirectories inside that checkout is combined. Nested repositories remain separate, and Git worktrees have their own checkout roots. Git discovery supports both `.git` directories and `.git` files.

Claude's deleted subdirectories can also be grouped when usage records identify an unambiguous original project directory and its current Git checkout agrees with the missing path's nearest existing ancestor. Existing nested repositories and symlink boundaries are respected. Missing original projects, ambiguous contexts, and other unresolved paths retain their recorded directory names.

Directories outside Git repositories also retain their recorded directory names. Repository grouping uses current local Git metadata, so its result can change when checkouts move or disappear. If Git is unavailable, recorded directories are retained.

Use `--by-directory` for the original directory-level view, without Git discovery:

```bash
ccusage projects --by-directory --all
ccusage projects --by-directory --json
```

Trailing path separators are ignored in both views. Codex uses the initial `cwd` in each session's metadata and keeps its existing deduplication, fork-history handling, and per-request pricing rules. Changing the grouping preserves usage totals.

When a source has a project identifier but no absolute working directory, it is shown with a source label, such as `[claude] encoded-project-name`. These identifiers are not guessed into filesystem paths or merged across agents by name. Usage with no project identity is included under **Unknown project**. Codex records explicitly marked `source: "ccusage_reconstruction"` without a directory are labelled **Restored usage (project unavailable)**. These records preserve historical totals without guessing which projects produced them. All remain in the totals.

## Date and Directory Filters

```bash
# All projects during a date range (inclusive)
ccusage projects --since 2026-01-01 --until 2026-12-31

# Projects within the current directory
ccusage projects --directory .

# Lowest cost first
ccusage projects --order asc
```

Date filters apply to individual usage records before project totals are calculated. Configuration defaults also apply, including date bounds in `defaults` or `commands.projects`. `--last` and `--sections` do not apply because this report has no calendar periods.

The directory filter applies to recorded working directories before repository grouping. Filtering to a subdirectory can therefore display its parent repository's name while counting only the selected subdirectory's usage. Claude entries without a recorded working directory can also match its encoded project directory, as in other unified reports. Unattributed usage cannot match a directory filter. See [CLI Options](/guide/cli-options#project-directory) for directory filtering in other reports.

## Output Options

```bash
ccusage projects --json
ccusage projects --json --by-agent
ccusage projects --compact
ccusage projects --with-models
ccusage projects --breakdown
ccusage projects --no-cost
ccusage projects --offline
```

Compact tables retain total tokens, including cache tokens. `--no-cost` removes cost fields from both table and JSON output. `--order` controls cost order even when cost fields are hidden. Pricing and missing-model warnings follow the same rules as other reports; see [Cost Modes](/guide/cost-modes).

Narrow terminals shorten long project labels; JSON output retains the full paths.

JSON output has a `projects` array and a `totals` object. Each project row includes:

| Field | Meaning |
| --- | --- |
| `project` | Full directory, source-specific identifier, or `Unknown project` |
| `projectPath` | Resolved repository root or recorded absolute directory, or `null` when it is unknown |
| `agents` | Names of the agents contributing to this project |
| `inputTokens`, `outputTokens` | Input and output token counts |
| `cacheCreationTokens`, `cacheReadTokens` | Cache token counts |
| `totalTokens`, `totalCost` | Combined usage and cost |
| `modelsUsed`, `modelBreakdowns` | Models and their usage/cost breakdowns |
| `agentBreakdowns` | Per-agent breakdowns, included with `--by-agent` |

The totals object preserves `unpricedModels` when some usage cannot be priced. See [JSON Output](/guide/json-output) for other report formats.

## Configuration

```json
{
  "commands": {
    "projects": {
      "since": "2026-01-01",
      "order": "desc"
    }
  }
}
```

Named Pi stores configured under `pi.stores` are included with their configured agent names, just as in other unified reports. See [Configuration](/guide/configuration).
