//! ИИ-помощник: диагностика и устранение типовых неисправностей Windows.
//!
//! Помощник работает в двух режимах: «совет» (только чтение и объяснение) и
//! «автопочинка» (изменения по шагам). Любое изменение проходит через
//! реестр инструментов и уровни риска, а необратимые действия запрещены.
//!
//! Модуль выключен по умолчанию и не выполняет сетевых запросов, пока в
//! настройках не задан поставщик модели.

pub mod agent;
pub mod cli;
pub mod credentials;
pub mod executor;
pub mod ffi;
pub mod fixbook;
pub mod presets;
pub mod provider;
pub mod remote;
pub mod registry;
pub mod scenario;
pub mod session;
pub mod settings;
pub mod snapshot;
pub mod tier;
pub mod usage;
pub mod voice;

pub use agent::{Agent, Finding, Step};
pub use executor::{run, CallPlan, ExecError, ToolOutcome};
pub use scenario::Scenario;
pub use provider::{AssistantTurn, ChatMessage, ModelConfig, Role, ToolCall};
pub use session::{Advice, Session, SessionMode};
pub use credentials::Credentials;
pub use fixbook::{FixBook, Outcome, Suggestion};
pub use presets::{AuthKind, ProviderPreset};
pub use remote::{RemoteDecision, RemoteRequest, RemoteResponse};
pub use snapshot::{UndoKind, UndoPlan};
pub use settings::{load, load_mode, load_model_config};
pub use usage::{Pricing, Usage};
pub use voice::{RecordingState, Transcription, VoiceConfig, VoiceSession};
pub use tier::{ActionTier, Decision};

/// Каталог инструментов для передачи модели.
pub fn tools_hint() -> String {
    registry::describe_for_model()
}

/// Включён ли помощник при текущих настройках.
pub fn is_enabled(config: &ModelConfig) -> bool {
    config.is_enabled()
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_e2e;
#[cfg(all(test, windows))]
mod tests_windows;
