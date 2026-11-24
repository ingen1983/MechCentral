//! Диалог с помощником: сбор диагностики, разбор ответа модели, учёт решений.
//!
//! Сессия не исполняет изменений сама: она формирует план вызова, а решение
//! о запуске принимает вызывающая сторона. Так подтверждение остаётся в UI,
//! а журнал решений ведётся в одном месте.

use super::executor::{self, CallPlan, ExecError, ToolOutcome};
use super::provider::{self, AssistantTurn, ChatMessage, ModelConfig, Role, ToolCall};
use super::registry;
use super::tier::{ActionTier, Decision};
use hbb_common::ResultType;
use serde::{Deserialize, Serialize};

/// Режим работы помощника.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionMode {
    /// Только чтение и объяснение; изменения не выполняются.
    Advice,
    /// Диагностика и устранение: изменения по уровням риска.
    Repair,
}

impl SessionMode {
    /// Допускает ли режим изменения состояния компьютера.
    pub fn allows_changes(self) -> bool {
        matches!(self, Self::Repair)
    }
}

/// Совет или следующий шаг, который помощник предлагает пользователю.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Advice {
    /// Текстовое объяснение без действий.
    Explain { text: String },
    /// Инструмент готов к запуску без подтверждения.
    Run { tool: String, command: String, tier: ActionTier },
    /// Инструмент требует подтверждения.
    Confirm { tool: String, command: String, tier: ActionTier },
    /// Вызов отклонён политикой.
    Refused { tool: String, reason: String },
    /// Диалог завершён.
    Done { text: String },
}

/// Запись журнала о принятом решении.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEntry {
    /// Имя инструмента.
    pub tool: String,
    /// Уровень риска.
    pub tier: ActionTier,
    /// Решение политики.
    pub decision: Decision,
    /// Признак подтверждения человеком.
    pub approved: bool,
    /// Код возврата, если инструмент исполнялся.
    pub exit_code: Option<i32>,
}

/// Состояние диалога с помощником.
pub struct Session {
    config: ModelConfig,
    mode: SessionMode,
    history: Vec<ChatMessage>,
    audit: Vec<AuditEntry>,
}

impl Session {
    /// Создаёт сессию в указанном режиме.
    pub fn new(config: ModelConfig, mode: SessionMode) -> Self {
        Self {
            config,
            mode,
            history: Vec::new(),
            audit: Vec::new(),
        }
    }

    /// Режим сессии.
    pub fn mode(&self) -> SessionMode {
        self.mode
    }

    /// Настройки модели.
    pub fn config(&self) -> &ModelConfig {
        &self.config
    }

    /// Журнал принятых решений.
    pub fn audit(&self) -> &[AuditEntry] {
        &self.audit
    }

    /// История диалога.
    pub fn history(&self) -> &[ChatMessage] {
        &self.history
    }

    /// Изменяемый доступ к истории для передачи собранных данных модели.
    pub fn history_mut(&mut self) -> &mut Vec<ChatMessage> {
        &mut self.history
    }

    /// Добавляет вопрос пользователя.
    pub fn ask(&mut self, question: impl Into<String>) {
        self.history
            .push(ChatMessage::new(Role::User, question.into()));
    }

    /// Готовит вызов инструмента по имени с учётом режима.
    ///
    /// В режиме «совет» изменения не предлагаются: вызывающий получает отказ,
    /// который можно показать пользователю.
    pub fn prepare(
        &self,
        name: &str,
        args: &std::collections::BTreeMap<String, String>,
    ) -> Result<CallPlan, ExecError> {
        let plan = executor::plan(name, args)?;
        if !self.mode.allows_changes() && plan.tool().tier != ActionTier::ReadOnly {
            return Err(ExecError::Denied(
                "в режиме «совет» изменения не выполняются".to_owned(),
            ));
        }
        Ok(plan)
    }

    /// Записывает решение в журнал.
    pub fn record(&mut self, plan: &CallPlan, approved: bool) -> Decision {
        let decision = executor::decide(plan, approved);
        self.audit.push(AuditEntry {
            tool: plan.tool().name.to_owned(),
            tier: plan.tool().tier,
            decision: decision.clone(),
            approved,
            exit_code: None,
        });
        decision
    }

    /// Отмечает код возврата последней записи журнала.
    pub fn record_outcome(&mut self, outcome: &ToolOutcome) {
        if let Some(entry) = self.audit.last_mut() {
            if entry.tool == outcome.tool {
                entry.exit_code = outcome.exit_code;
            }
        }
    }

    /// Исполняет инструмент и дополняет историю результатом.
    pub async fn execute(
        &mut self,
        name: &str,
        args: &std::collections::BTreeMap<String, String>,
        approved: bool,
    ) -> Result<ToolOutcome, ExecError> {
        let plan = self.prepare(name, args)?;
        let decision = self.record(&plan, approved);
        if decision.needs_approval() {
            return Err(ExecError::Denied(format!(
                "инструмент '{}' ожидает подтверждения",
                plan.tool().name
            )));
        }
        let outcome = executor::execute(&plan).await?;
        self.record_outcome(&outcome);
        self.history
            .push(ChatMessage::tool_result(outcome.tool.clone(), outcome.as_untrusted()));
        Ok(outcome)
    }

    /// Превращает шаг модели в совет для интерфейса.
    pub fn advise(&self, turn: &AssistantTurn) -> Advice {
        if let Some(call) = turn.tool_calls.first() {
            return self.advise_call(call);
        }
        match &turn.content {
            Some(text) if !text.trim().is_empty() => Advice::Explain { text: text.clone() },
            _ => Advice::Done {
                text: "Диагностика завершена.".to_owned(),
            },
        }
    }

    /// Разбирает один вызов инструмента и объясняет, что произойдёт.
    fn advise_call(&self, call: &ToolCall) -> Advice {
        let spec = match registry::find(&call.name) {
            Some(spec) => spec,
            None => {
                return Advice::Refused {
                    tool: call.name.clone(),
                    reason: "инструмент не зарегистрирован".to_owned(),
                }
            }
        };
        if !self.mode.allows_changes() && spec.tier != ActionTier::ReadOnly {
            return Advice::Refused {
                tool: call.name.clone(),
                reason: "в режиме «совет» изменения не выполняются".to_owned(),
            };
        }
        let plan = match self.prepare(&call.name, &call.args) {
            Ok(plan) => plan,
            Err(e) => {
                return Advice::Refused {
                    tool: call.name.clone(),
                    reason: e.to_string(),
                }
            }
        };
        if plan.needs_approval() {
            Advice::Confirm {
                tool: spec.name.to_owned(),
                command: plan.command().to_owned(),
                tier: spec.tier,
            }
        } else {
            Advice::Run {
                tool: spec.name.to_owned(),
                command: plan.command().to_owned(),
                tier: spec.tier,
            }
        }
    }

    /// Отправляет историю модели и возвращает следующий шаг.
    ///
    /// При выключенном помощнике возвращает пояснение вместо сетевого запроса.
    pub async fn step(&mut self) -> ResultType<AssistantTurn> {
        if !self.config.is_enabled() {
            return Ok(AssistantTurn::text(
                "ИИ-помощник выключен. Настройте модель в параметрах.",
            ));
        }
        provider::log_request(&self.config);
        let provider = provider::OpenAiCompatibleProvider::new(self.config.clone())?;
        let hint = provider::system_prompt(&super::tools_hint());
        let turn = provider.chat(&self.history, &hint).await?;
        if let Some(text) = &turn.content {
            if turn.tool_calls.is_empty() {
                self.history
                    .push(ChatMessage::new(Role::Assistant, text.clone()));
            }
        }
        Ok(turn)
    }
}

/// Возвращает набор инструментов, доступных в режиме.
pub fn tools_for_mode(mode: SessionMode) -> Vec<&'static str> {
    registry::TOOLS
        .iter()
        .filter(|t| {
            t.tier.is_allowed() && (mode.allows_changes() || t.tier == ActionTier::ReadOnly)
        })
        .map(|t| t.name)
        .collect()
}
