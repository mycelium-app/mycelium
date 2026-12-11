use mycelium_proto::api::{ApprovalPreset, IntegrationPolicy, PolicyLevel, ToolKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Preset,
    Type,
    Tool,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::Preset => "preset",
            Source::Type => "type",
            Source::Tool => "tool",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Effective {
    pub ask: bool,
    pub edit: bool,
    pub ask_source: Source,
    pub edit_source: Source,
}

fn resolve(level: &PolicyLevel, tool: &str, kind: ToolKind, preset: bool) -> (bool, Source) {
    if let Some(value) = level.tools.get(tool) {
        return (*value, Source::Tool);
    }

    let by_type = match kind {
        ToolKind::Read => level.read,
        ToolKind::Write => level.write,
    };

    match by_type {
        Some(value) => (value, Source::Type),
        None => (preset, Source::Preset),
    }
}

pub fn effective(policy: &IntegrationPolicy, tool: &str, kind: ToolKind) -> Effective {
    let asks_by_preset = match policy.preset {
        ApprovalPreset::AskWrites => kind == ToolKind::Write,
        ApprovalPreset::AskAll | ApprovalPreset::AskAllEdit => true,
        ApprovalPreset::DontAsk => false,
    };
    let (ask, ask_source) = resolve(&policy.ask, tool, kind, asks_by_preset);
    let (edit, edit_source) = resolve(&policy.edit, tool, kind, policy.preset == ApprovalPreset::AskAllEdit);

    Effective { ask, edit, ask_source, edit_source }
}
