//! Выполнение диагностики на управляемой машине.
//!
//! Проблема всегда на стороне пользователя: принтер не печатает и звук
//! пропадает именно у него. Поэтому проверки выполняются на управляемой
//! машине, а не на компьютере оператора.
//!
//! Канал уже существует: терминальная подсистема RustDesk передаёт действие
//! на управляемую сторону и возвращает ответ. Помощник использует тот же
//! путь, поэтому не требуется менять формат сообщений протокола.
//!
//! Этот модуль отвечает за две вещи:
//! 1) превращает подготовленный вызов инструмента в текст запроса;
//! 2) разбирает ответ управляемой стороны в результат инструмента.

use super::executor::ToolOutcome;
use super::registry;
use super::tier::ActionTier;
use hbb_common::ResultType;
use serde::{Deserialize, Serialize};

/// Запрос на выполнение инструмента на управляемой машине.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteRequest {
    /// Имя инструмента из реестра.
    pub tool: String,
    /// Команда, готовая к запуску; уже проверена на стороне оператора.
    pub command: String,
    /// Уровень риска: управляемая сторона может отказать в изменении.
    pub tier: ActionTier,
}

impl RemoteRequest {
    /// Собирает запрос по имени инструмента и уже проверенной команде.
    pub fn new(tool: &str, command: &str, tier: ActionTier) -> Self {
        Self {
            tool: tool.to_owned(),
            command: command.to_owned(),
            tier,
        }
    }

    /// Текст для передачи по существующему каналу терминала.
    ///
    /// Формат простой и однозначный: имя инструмента, уровень и команда.
    /// Управляемая сторона обязана сверить имя инструмента с реестром и
    /// отказать, если имя неизвестно.
    pub fn encode(&self) -> String {
        format!(
            "AI-TOOL\t{}\t{}\t{}",
            self.tool,
            self.tier as u8,
            self.command
        )
    }

    /// Разбирает запрос, полученный управляемой стороной.
    ///
    /// Возвращает ошибку, если строка повреждена: лучше отказать, чем
    /// выполнить не то, что просили.
    pub fn decode(text: &str) -> ResultType<Self> {
        let mut parts = text.splitn(4, '\t');
        let marker = parts.next().unwrap_or_default();
        if marker != "AI-TOOL" {
            return Err(hbb_common::anyhow::anyhow!("не запрос инструмента"));
        }
        let tool = parts
            .next()
            .ok_or_else(|| hbb_common::anyhow::anyhow!("не указан инструмент"))?
            .to_owned();
        let tier_num: u8 = parts
            .next()
            .ok_or_else(|| hbb_common::anyhow::anyhow!("не указан уровень"))?
            .parse()
            .map_err(|_| hbb_common::anyhow::anyhow!("уровень не распознан"))?;
        let command = parts
            .next()
            .ok_or_else(|| hbb_common::anyhow::anyhow!("не указана команда"))?
            .to_owned();
        let tier = tier_from_u8(tier_num)
            .ok_or_else(|| hbb_common::anyhow::anyhow!("неизвестный уровень риска"))?;
        Ok(Self {
            tool,
            command,
            tier,
        })
    }

    /// Проверяет запрос на управляемой стороне перед выполнением.
    ///
    /// Управляемая сторона не доверяет оператору: она сверяет имя инструмента
    /// с реестром и убеждается, что команда совпадает с шаблоном. Так
    /// подделанный или устаревший запрос не выполнит чужую команду.
    pub fn verify(&self) -> Result<(), String> {
        let spec = registry::find(&self.tool)
            .ok_or_else(|| format!("инструмент '{}' отсутствует в реестре", self.tool))?;
        if spec.tier != self.tier {
            return Err(format!(
                "уровень риска для '{}' не совпадает с реестром",
                self.tool
            ));
        }
        if !command_matches_template(spec.command, &self.command) {
            return Err(format!(
                "команда для '{}' не соответствует шаблону",
                self.tool
            ));
        }
        if spec.tier == ActionTier::Forbidden {
            return Err(format!("инструмент '{}' запрещён", self.tool));
        }
        Ok(())
    }
}

/// Сравнивает команду с шаблоном, допуская подстановку вместо меток.
///
/// Значения аргументов заранее проверены на отсутствие символов оболочки,
/// поэтому достаточно убедиться, что неизменные части шаблона на месте.
fn command_matches_template(template: &str, command: &str) -> bool {
    let mut rest = command;
    let mut parts = template.split('{').peekable();
    while let Some(part) = parts.next() {
        let head = match part.split_once('}') {
            // Часть шаблона до метки должна идти подряд.
            None => part,
            Some((_, tail)) => tail,
        };
        if head.is_empty() {
            if parts.peek().is_none() {
                return true;
            }
            continue;
        }
        match rest.find(head) {
            Some(index) => rest = &rest[index + head.len()..],
            None => return false,
        }
        if parts.peek().is_none() {
            // Последняя неизменная часть должна быть в конце команды.
            return rest.is_empty();
        }
    }
    true
}

/// Приводит номер уровня к значению перечисления.
fn tier_from_u8(value: u8) -> Option<ActionTier> {
    match value {
        0 => Some(ActionTier::ReadOnly),
        1 => Some(ActionTier::Reversible),
        2 => Some(ActionTier::ConfirmRequired),
        3 => Some(ActionTier::Forbidden),
        _ => None,
    }
}

/// Результат, полученный от управляемой машины.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteResponse {
    /// Имя выполненного инструмента.
    pub tool: String,
    /// Код возврата.
    pub exit_code: Option<i32>,
    /// Вывод команды.
    pub output: String,
    /// Признак превышения времени.
    pub timed_out: bool,
}

impl RemoteResponse {
    /// Превращает ответ в результат инструмента для остальной логики.
    pub fn into_outcome(self) -> ToolOutcome {
        let tier = registry::find(&self.tool)
            .map(|s| s.tier)
            .unwrap_or(ActionTier::ReadOnly);
        ToolOutcome {
            tool: self.tool,
            tier,
            exit_code: self.exit_code,
            output: self.output,
            truncated: false,
            timed_out: self.timed_out,
        }
    }

    /// Кодирует ответ для передачи оператору.
    pub fn encode(&self) -> String {
        let exit = self
            .exit_code
            .map(|c| c.to_string())
            .unwrap_or_default();
        format!(
            "AI-RESULT\t{}\t{}\t{}\t{}",
            self.tool,
            exit,
            if self.timed_out { 1 } else { 0 },
            self.output.replace('\n', "\\n")
        )
    }

    /// Разбирает ответ, полученный оператором.
    pub fn decode(text: &str) -> ResultType<Self> {
        let mut parts = text.splitn(5, '\t');
        let marker = parts.next().unwrap_or_default();
        if marker != "AI-RESULT" {
            return Err(hbb_common::anyhow::anyhow!("не ответ инструмента"));
        }
        let tool = parts
            .next()
            .ok_or_else(|| hbb_common::anyhow::anyhow!("не указан инструмент"))?
            .to_owned();
        let exit_code = parts
            .next()
            .filter(|s| !s.is_empty())
            .and_then(|s| s.parse().ok());
        let timed_out = parts.next().unwrap_or_default() == "1";
        let output = parts
            .next()
            .unwrap_or_default()
            .replace("\\n", "\n");
        Ok(Self {
            tool,
            exit_code,
            output,
            timed_out,
        })
    }
}

/// Решение управляемой стороны по входящему запросу.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "decision", content = "reason")]
pub enum RemoteDecision {
    /// Выполнять можно.
    Allow,
    /// Нужно подтверждение пользователя за тем компьютером.
    AskUser(String),
    /// Выполнять нельзя.
    Deny(String),
}

/// Определяет, как управляемая сторона должна поступить с запросом.
///
/// Правило простое и намеренно строгое: чтение выполняется сразу, обратимое
/// изменение — сразу, значимое изменение требует согласия человека за тем
/// компьютером, запрещённое отклоняется.
pub fn decide(request: &RemoteRequest) -> RemoteDecision {
    if let Err(reason) = request.verify() {
        return RemoteDecision::Deny(reason);
    }
    match request.tier {
        ActionTier::ReadOnly | ActionTier::Reversible => RemoteDecision::Allow,
        ActionTier::ConfirmRequired => RemoteDecision::AskUser(format!(
            "Помощник просит выполнить: {}",
            request.command
        )),
        ActionTier::Forbidden => RemoteDecision::Deny("действие запрещено".to_owned()),
    }
}
/// Выполняет проверку на этой машине так же, как это сделала бы управляемая
/// сторона после получения запроса.
///
/// Нужно для двух случаев: когда оператор и есть владелец компьютера, и для
/// проверки сценария из командной строки. Запрос проходит те же проверки,
/// что и при работе по сети, поэтому подделать его здесь так же нельзя.
pub fn run_local(request: &RemoteRequest) -> ResultType<RemoteResponse> {
    request
        .verify()
        .map_err(|reason| hbb_common::anyhow::anyhow!(reason))?;
    match decide(request) {
        RemoteDecision::Allow => {}
        RemoteDecision::AskUser(_) => {
            // Без подтверждения человека изменение не выполняется. Решение о
            // подтверждении принимает вызывающая сторона — интерфейс или
            // командная строка, — и только затем вызывает выполнение.
            return Err(hbb_common::anyhow::anyhow!(
                "действие требует подтверждения человека"
            ));
        }
        RemoteDecision::Deny(reason) => return Err(hbb_common::anyhow::anyhow!(reason)),
    }
    let command = super::registry::find(&request.tool)
        .map(|spec| spec.command)
        .ok_or_else(|| hbb_common::anyhow::anyhow!("инструмент не найден"))?;
    let _ = command;
    let outcome = run_blocking(&request.command)?;
    Ok(RemoteResponse {
        tool: request.tool.clone(),
        exit_code: outcome.exit_code,
        output: outcome.output,
        timed_out: outcome.timed_out,
    })
}

/// Запускает команду и дожидается её завершения.
///
/// Здесь создаётся отдельный короткоживущий runtime: командная строка и
/// интерфейс вызывают помощника из синхронного кода, где runtime уже занят.
fn run_blocking(command: &str) -> ResultType<super::executor::ToolOutcome> {
    let rt = hbb_common::tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async {
        let mut outcome = super::executor::run_command(command).await?;
        outcome.tool = String::new();
        Ok(outcome)
    })
}
