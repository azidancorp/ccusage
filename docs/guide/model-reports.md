# Model Usage

Show all recorded usage grouped by exact model label across every detected supported agent:

```bash
ccusage models
```

Each model has one row with input, output, cache, total token counts, and cost. The default includes all recorded history and sorts by total cost, highest first. Exact labels remain distinct: for example, `gpt-5` and `[pi] gpt-5` are separate rows because they are reported through different sources or stores.

Usage records without a model label are grouped under `unknown` so the report total remains consistent with the underlying usage records.

## Date and Directory Filters

```bash
# Models during a date range (inclusive)
ccusage models --since 2026-01-01 --until 2026-12-31

# Models within the current directory
ccusage models .
ccusage models --directory .

# Lowest cost first
ccusage models --order asc
```

The positional directory form is shorthand for `--directory`; specify only one directory. Date filters apply to individual usage records before model totals are calculated. Configuration defaults also apply, including date bounds in `defaults` or `commands.models`. `--last` and `--sections` do not apply because this report has no calendar periods.

## Output Options

```bash
ccusage models --json
ccusage models --compact
ccusage models --no-cost
ccusage models --offline
```

JSON output has a `models` array and a `totals` object. Each model row includes `modelName`, token fields, `totalTokens`, and `cost`; optional pricing fields such as `missingPricing`, `estimatedPricing`, and `storedCost` are preserved when present. `--no-cost` removes cost fields from both table and JSON output while retaining pricing-availability markers.

The totals object preserves `unpricedModels` and `estimatedModels` when present. See [JSON Output](/guide/json-output) and [Cost Modes](/guide/cost-modes).

## Configuration

```json
{
	"commands": {
		"models": {
			"since": "2026-01-01",
			"order": "desc"
		}
	}
}
```

Named Pi stores configured under `pi.stores` are included with their configured agent names and model prefixes, just as in other unified reports. Source defaults such as custom source paths are also applied while each source is loaded. See [Configuration](/guide/configuration).

For a time-bucketed view with per-model rows inside each day, week, month, or session, use `--breakdown` with the corresponding report, such as `ccusage monthly --breakdown`. For project totals, see [Project Usage](/guide/project-reports).
