//! Цикл работы помощника: диагностика → вывод → починка → проверка.
//!
//! Оркестратор не доверяет модели в выборе того, что исполнять: он сам
//! выполняет безопасный набор проверок, а изменения предлагает отдельным
//! шагом. После каждого изменения выполняется повторная проверка тем же
//! инструментом чтения, чтобы пользователь видел результат, а не обещание.

use super::executor::{CallPlan, ExecError, ToolOutcome};
use super::provider::{AssistantTurn, ChatMessage, ModelConfig};
use super::registry;
use super::remote::{RemoteRequest, RemoteResponse};
use super::fixbook::{FixBook, Outcome};
use super::scenario::{self, Scenario};
use super::session::{Session, SessionMode};
use super::snapshot::{self, UndoPlan};
use super::tier::ActionTier;
use hbb_common::{log, ResultType};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Итог одного шага помощника, пригодный для показа пользователю.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Step {
    /// Жалоба не распознана: нужен уточняющий вопрос.
    Clarify { question: String, scenario: String },
    /// Собраны результаты проверок.
    Diagnosed {
        scenario: String,
        findings: Vec<Finding>,
    },
    /// Предложено изменение, требующее подтверждения.
    Proposed {
        tool: String,
        command: String,
        tier: ActionTier,
        reason: String,
        /// Способ отката, если он предусмотрен для этого действия.
        undo: Option<UndoPlan>,
    },
    /// Изменение выполнено и проверено.
    Repaired {
        tool: String,
        /// Выполнялась ли проверка результата.
        verified: bool,
        /// Подтвердила ли проверка, что проблема устранена.
        verified_ok: bool,
        detail: String,
        /// Способ отката, если он предусмотрен.
        undo: Option<UndoPlan>,
    },
    /// Изменение не удалось.
    Failed {
        tool: String,
        detail: String,
    },
    /// Текстовое объяснение от модели.
    Explain { text: String },
}

/// Результат одной проверки.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    /// Имя инструмента.
    pub tool: String,
    /// Успешно ли выполнена проверка.
    pub success: bool,
    /// Вывод, пригодный для показа и для передачи модели.
    pub output: String,
}

/// Оркестратор одного обращения пользователя.
pub struct Agent {
    session: Session,
    scenario: Scenario,
    fixes: FixBook,
}

impl Agent {
    /// Создаёт помощника в указанном режиме.
    pub fn new(config: ModelConfig, mode: SessionMode) -> Self {
        Self {
            session: Session::new(config, mode),
            scenario: Scenario::Unknown,
            fixes: FixBook::new(),
        }
    }

    /// Распознанный сценарий.
    pub fn scenario(&self) -> Scenario {
        self.scenario
    }

    /// Доступ к сессии для журнала и истории.
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Память о том, какие действия помогали.
    pub fn fixes(&self) -> &FixBook {
        &self.fixes
    }

    /// Изменяемый доступ к памяти.
    pub fn fixes_mut(&mut self) -> &mut FixBook {
        &mut self.fixes
    }

    /// Подсказывает проверенные ранее действия для текущего сценария.
    pub fn suggest(&self) -> Vec<super::fixbook::Suggestion> {
        self.fixes.worth_trying(self.scenario)
    }

    /// Изменяемый доступ к сессии.
    pub fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }

    /// Первый шаг: распознать жалобу и собрать безопасную диагностику.
    ///
    /// Выполняются только инструменты чтения, поэтому подтверждение не
    /// требуется. Сценарий возвращается вместе с результатами.
    pub async fn diagnose(&mut self, complaint: &str) -> Result<Step, ExecError> {
        self.scenario = scenario::detect(complaint);
        self.session.ask(complaint);
        if scenario::needs_clarification(self.scenario) {
            return Ok(Step::Clarify {
                question: scenario::clarification_question().to_owned(),
                scenario: self.scenario.title().to_owned(),
            });
        }
        let mut findings = Vec::new();
        for name in self.scenario.runbook() {
            // Аргументы диагностических проверок не требуются: шаблоны
            // рассчитаны на работу без параметров.
            match self.session.execute(name, &BTreeMap::new(), false).await {
                Ok(outcome) => findings.push(Finding {
                    tool: outcome.tool.clone(),
                    success: outcome.is_success(),
                    output: outcome.output.clone(),
                }),
                Err(e) => {
                    log::debug!("AI assistant diagnostic '{}' skipped: {}", name, e);
                    findings.push(Finding {
                        tool: (*name).to_owned(),
                        success: false,
                        output: e.to_string(),
                    });
                }
            }
        }
        Ok(Step::Diagnosed {
            scenario: self.scenario.title().to_owned(),
            findings,
        })
    }

    /// Готовит изменение по имени инструмента.
    ///
    /// В режиме «совет» изменения запрещены: возвращается объяснение.
    pub fn propose(
        &self,
        name: &str,
        args: &BTreeMap<String, String>,
    ) -> Result<CallPlan, ExecError> {
        self.session.prepare(name, args)
    }

    /// Готовит набор проверок для выполнения на управляемой машине.
    ///
    /// Отдельный путь рядом с локальным: проблема у пользователя, поэтому
    /// проверки выполняются там, а не на компьютере оператора. Возвращаются
    /// только инструменты чтения, поэтому подтверждение не требуется.
    ///
    /// Жалоба распознаётся здесь же, чтобы сценарий был известен до похода
    /// на управляемую машину.
    pub fn diagnose_requests(&mut self, complaint: &str) -> Result<Vec<RemoteRequest>, Step> {
        self.scenario = scenario::detect(complaint);
        self.session.ask(complaint);
        if scenario::needs_clarification(self.scenario) {
            return Err(Step::Clarify {
                question: scenario::clarification_question().to_owned(),
                scenario: self.scenario.title().to_owned(),
            });
        }
        let mut requests = Vec::with_capacity(self.scenario.runbook().len());
        for name in self.scenario.runbook() {
            let Some(spec) = registry::find(name) else {
                continue;
            };
            requests.push(RemoteRequest::new(spec.name, spec.command, spec.tier));
        }
        Ok(requests)
    }

    /// Принимает результаты проверок, выполненных на управляемой машине.
    ///
    /// Управляемая сторона уже сверила имя инструмента, шаблон команды и
    /// уровень риска; здесь результат только приводится к общему виду и
    /// записывается в историю для передачи модели.
    pub fn accept_findings(&mut self, responses: &[RemoteResponse]) -> Step {
        let mut findings = Vec::with_capacity(responses.len());
        for response in responses {
            let outcome = response.clone().into_outcome();
            findings.push(Finding {
                tool: outcome.tool.clone(),
                success: outcome.is_success(),
                output: outcome.output.clone(),
            });
            self.session
                .history_mut()
                .push(ChatMessage::tool_result(outcome.tool.clone(), outcome.as_untrusted()));
        }
        Step::Diagnosed {
            scenario: self.scenario.title().to_owned(),
            findings,
        }
    }

    /// Готовит изменение к выполнению на управляемой машине.
    ///
    /// Возвращает запрос для управляемой стороны либо шаг с предложением,
    /// если действие требует подтверждения.
    pub fn repair_request(
        &self,
        name: &str,
        args: &BTreeMap<String, String>,
        approved: bool,
    ) -> Result<Result<RemoteRequest, Step>, ExecError> {
        let plan = self.session.prepare(name, args)?;
        let spec = plan.tool();
        if plan.needs_approval() && !approved {
            return Ok(Err(Step::Proposed {
                tool: spec.name.to_owned(),
                command: plan.command().to_owned(),
                tier: spec.tier,
                reason: "действие изменяет систему и требует подтверждения".to_owned(),
                undo: snapshot::plan_for(name),
            }));
        }
        Ok(Ok(RemoteRequest::new(
            spec.name,
            plan.command(),
            spec.tier,
        )))
    }

    /// Записывает итог починки, выполненной на управляемой машине.
    pub fn accept_repair(
        &mut self,
        response: &RemoteResponse,
        undo: Option<UndoPlan>,
    ) -> Step {
        let outcome = response.clone().into_outcome();
        if !outcome.is_success() {
            return Step::Failed {
                tool: outcome.tool.clone(),
                detail: summarize_outcome(&outcome),
            };
        }
        self.fixes.record(
            self.scenario,
            &outcome.tool,
            Outcome::Helped,
            now_secs(),
        );
        Step::Repaired {
            tool: outcome.tool.clone(),
            verified: false,
            verified_ok: false,
            detail: summarize_outcome(&outcome),
            undo,
        }
    }

    /// Применяет изменение, проверяет результат и запоминает опыт.
    ///
    /// Перед изменением готовится точка отката, если она предусмотрена для
    /// этого действия. После применения выполняется проверка тем же
    /// инструментом чтения, а итог записывается в память помощника: при
    /// следующем похожем обращении проверенное действие предлагается первым.
    pub async fn repair(
        &mut self,
        name: &str,
        args: &BTreeMap<String, String>,
        approved: bool,
    ) -> Result<Step, ExecError> {
        let plan = self.session.prepare(name, args)?;
        let spec = plan.tool();
        let undo = snapshot::plan_for(name);
        if plan.needs_approval() && !approved {
            return Ok(Step::Proposed {
                tool: spec.name.to_owned(),
                command: plan.command().to_owned(),
                tier: spec.tier,
                reason: "действие изменяет систему и требует подтверждения".to_owned(),
                undo,
            });
        }
        // Точка отката готовится до изменения: после него сохранять уже нечего.
        if spec.tier != ActionTier::ReadOnly {
            if let Some(plan) = &undo {
                if plan.is_prepared() {
                    if let Err(e) = self.prepare_undo(plan).await {
                        log::warn!("AI assistant could not prepare undo for {}: {}", name, e);
                    }
                }
            }
        }
        let outcome = match self.session.execute(name, args, approved).await {
            Ok(outcome) => outcome,
            Err(e) => {
                return Ok(Step::Failed {
                    tool: name.to_owned(),
                    detail: e.to_string(),
                })
            }
        };
        if !outcome.is_success() {
            return Ok(Step::Failed {
                tool: name.to_owned(),
                detail: summarize_outcome(&outcome),
            });
        }
        let verified = self.verify(spec.verify_with).await;
        let verified_ok = verified.as_ref().is_some_and(|o| o.is_success());
        self.fixes.record(
            self.scenario,
            name,
            if verified_ok {
                Outcome::Helped
            } else {
                Outcome::DidNotHelp
            },
            now_secs(),
        );
        Ok(Step::Repaired {
            tool: name.to_owned(),
            verified: verified.is_some(),
            verified_ok,
            detail: summarize_outcome(&outcome),
            undo,
        })
    }

    /// Выполняет подготовку отката через инструмент реестра.
    ///
    /// Произвольные команды здесь не запускаются: подготовка отката — такое
    /// же именованное действие, как и всё остальное.
    async fn prepare_undo(&mut self, plan: &UndoPlan) -> Result<(), ExecError> {
        let tool = match plan.prepare_tool.as_deref() {
            Some(tool) => tool,
            None => return Ok(()),
        };
        match self.session.execute(tool, &BTreeMap::new(), false).await {
            Ok(outcome) if outcome.is_success() => Ok(()),
            Ok(outcome) => Err(ExecError::Spawn(format!(
                "подготовка отката вернула код {:?}",
                outcome.exit_code
            ))),
            Err(e) => Err(e),
        }
    }

    /// Выполняет проверочный инструмент, если он задан.
    async fn verify(&mut self, tool: Option<&'static str>) -> Option<ToolOutcome> {
        let name = tool?;
        if registry::find(name).is_none() {
            return None;
        }
        match self.session.execute(name, &BTreeMap::new(), false).await {
            Ok(outcome) => Some(outcome),
            Err(e) => {
                log::debug!("AI assistant verification '{}' skipped: {}", name, e);
                None
            }
        }
    }

    /// Спрашивает модель, что делать дальше, передавая ей собранные данные.
    pub async fn ask_model(&mut self, findings: &[Finding]) -> ResultType<Step> {
        if !self.session.config().is_enabled() {
            return Ok(Step::Explain {
                text: "ИИ-помощник выключен: настройте модель, чтобы получить разбор.".to_owned(),
            });
        }
        let summary = findings
            .iter()
            .map(|f| format!("[{}] {}", f.tool, f.output))
            .collect::<Vec<_>>()
            .join("\n");
        self.session
            .history_mut()
            .push(ChatMessage::tool_result("diagnostics", summary));
        let turn: AssistantTurn = self.session.step().await?;
        Ok(match self.session.advise(&turn) {
            super::session::Advice::Explain { text } => Step::Explain { text },
            super::session::Advice::Confirm { tool, command, tier } => Step::Proposed {
                undo: snapshot::plan_for(&tool),
                tool,
                command,
                tier,
                reason: "предложено моделью, требуется подтверждение".to_owned(),
            },
            // Модель предложила безопасное действие: оно не исполняется здесь
            // автоматически, а показывается как готовое к запуску, чтобы
            // решение оставалось за пользователем.
            super::session::Advice::Run { tool, command, tier } => Step::Proposed {
                undo: snapshot::plan_for(&tool),
                tool,
                command,
                tier,
                reason: "предложено моделью, можно выполнить".to_owned(),
            },
            super::session::Advice::Refused { tool, reason } => Step::Failed {
                tool,
                detail: reason,
            },
            super::session::Advice::Done { text } => Step::Explain { text },
        })
    }
}

/// Текущее время в секундах от начала эпохи для записей памяти.
fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Короткое описание результата для интерфейса.
fn summarize_outcome(outcome: &ToolOutcome) -> String {
    if outcome.timed_out {
        return "превышено время выполнения".to_owned();
    }
    let head: String = outcome.output.chars().take(200).collect();
    if head.trim().is_empty() {
        format!("код возврата {:?}", outcome.exit_code)
    } else {
        head
    }
}
