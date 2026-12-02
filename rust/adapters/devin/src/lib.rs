use ccusage_adapter_common::source::{Detection, EntryDescriptor, EntrySource, LoadContext};
use ccusage_core::{
    LoadedEntry, Result, TimestampMs, TokenUsageRaw, cli, cli::AgentCommandArgs, date_at,
    debug_log, total_usage_tokens,
};

mod cache;
mod loader;
mod parser;
mod paths;

pub struct Devin;
pub static SOURCE: Devin = Devin;

impl EntrySource for Devin {
    fn descriptor(&self) -> EntryDescriptor {
        EntryDescriptor {
            session: ccusage_adapter_common::source::SessionShape::WithActivity,
            table: ccusage_adapter_common::source::TableStyle::AutoCacheCreation,
            detection: Detection::NonEmptyOrHasData(paths::has_data),
            ..EntryDescriptor::standard("devin", "Devin CLI")
        }
    }

    fn load_entries(&self, cx: &LoadContext<'_>) -> Result<Vec<LoadedEntry>> {
        loader::load_entries_for_context(cx)
    }
}

pub fn run(args: AgentCommandArgs) -> Result<()> {
    SOURCE.run_focused(args)
}
