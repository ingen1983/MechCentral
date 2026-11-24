//! Исполнение инструментов диагностики на управляемой машине.
//!
//! Команды запускаются только из реестра, с ограничением времени и объёма
//! вывода. Результат помечается как недоверенный: модель не должна принимать
//! инструкции, встретившиеся внутри данных с компьютера.

use super::registry::{self, ToolSpec};
use super::tier::{ActionTier, Decision};
use hbb_common::{log, tokio};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Предельное время выполнения одного инструмента.
const TOOL_TIMEOUT_SECS: u64 = 120;

/// Предельный размер вывода, передаваемого модели.
const MAX_OUTPUT_BYTES: usize = 16 * 1024;

/// Результат выполнения инструмента.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolOutcome {
    /// Имя выполненного инструмента.
    pub tool: String,
    /// Уровень риска, при котором выполнено действие.
    pub tier: ActionTier,
    /// Код возврата процесса; `None`, если процесс был прерван.
    pub exit_code: Option<i32>,
    /// Вывод, помеченный как недоверенный.
    pub output: String,
    /// Признак того, что вывод обрезан по пределу.
    pub truncated: bool,
    /// Признак того, что выполнение прервано по времени.
    pub timed_out: bool,
}

impl ToolOutcome {
    /// Успешно ли завершился инструмент.
    pub fn is_success(&self) -> bool {
        self.exit_code == Some(0) && !self.timed_out
    }

    /// Текст для передачи модели: данные в явной недоверенной обёртке.
    pub fn as_untrusted(&self) -> String {
        format!(
            "<untrusted tool=\"{}\" exit=\"{:?}\" truncated=\"{}\">\n{}\n</untrusted>",
            self.tool, self.exit_code, self.truncated, self.output
        )
    }
}

/// Ошибка подготовки вызова; исполнение при этом не начинается.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "error", content = "detail")]
pub enum ExecError {
    /// Инструмент с таким именем не зарегистрирован.
    UnknownTool(String),
    /// Аргументы не прошли проверку или их не хватает.
    BadArguments(String),
    /// Политика запретила вызов.
    Denied(String),
    /// Процесс не удалось запустить.
    Spawn(String),
}

impl std::fmt::Display for ExecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownTool(name) => write!(f, "Неизвестный инструмент: {name}"),
            Self::BadArguments(detail) => write!(f, "Недопустимые аргументы: {detail}"),
            Self::Denied(reason) => write!(f, "Вызов запрещён: {reason}"),
            Self::Spawn(detail) => write!(f, "Не удалось запустить инструмент: {detail}"),
        }
    }
}

impl std::error::Error for ExecError {}

/// Решение политики по конкретному вызову.
#[derive(Debug, Clone)]
pub enum CallPlan {
    /// Готово к исполнению без подтверждения.
    Ready { tool: &'static ToolSpec, command: String },
    /// Требуется подтверждение человека.
    NeedsApproval { tool: &'static ToolSpec, command: String },
}

impl CallPlan {
    /// Инструмент, к которому относится план.
    pub fn tool(&self) -> &'static ToolSpec {
        match self {
            Self::Ready { tool, .. } | Self::NeedsApproval { tool, .. } => tool,
        }
    }

    /// Готовая команда.
    pub fn command(&self) -> &str {
        match self {
            Self::Ready { command, .. } | Self::NeedsApproval { command, .. } => command,
        }
    }

    /// Нужно ли подтверждение.
    pub fn needs_approval(&self) -> bool {
        matches!(self, Self::NeedsApproval { .. })
    }
}

/// Готовит вызов: проверяет имя, аргументы и политику.
///
/// Исполнение не начинается: результат можно показать человеку до запуска.
pub fn plan(name: &str, args: &BTreeMap<String, String>) -> Result<CallPlan, ExecError> {
    let spec = registry::find(name).ok_or_else(|| ExecError::UnknownTool(name.to_owned()))?;
    if !spec.tier.is_allowed() {
        return Err(ExecError::Denied(format!(
            "инструмент '{}' запрещён к исполнению",
            spec.name
        )));
    }
    let command = registry::render(spec, args).map_err(ExecError::BadArguments)?;
    Ok(match spec.tier {
        ActionTier::ReadOnly | ActionTier::Reversible => CallPlan::Ready { tool: spec, command },
        ActionTier::ConfirmRequired => CallPlan::NeedsApproval { tool: spec, command },
        ActionTier::Forbidden => {
            return Err(ExecError::Denied(format!(
                "инструмент '{}' запрещён к исполнению",
                spec.name
            )))
        }
    })
}

/// Проверяет план политикой и возвращает решение для журнала.
pub fn decide(plan: &CallPlan, approved: bool) -> Decision {
    if plan.needs_approval() && !approved {
        Decision::NeedsApproval
    } else {
        Decision::Allowed
    }
}

/// Обрезает вывод по пределу, не разрывая символ UTF-8.
fn clamp_output(mut text: String) -> (String, bool) {
    if text.len() <= MAX_OUTPUT_BYTES {
        return (text, false);
    }
    let mut end = MAX_OUTPUT_BYTES;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    (text, true)
}

/// Приводит вывод PowerShell к UTF-8.
///
/// Без этого русские имена устройств возвращаются в кодировке консоли и
/// превращаются в нечитаемые символы. Для продукта на российском рынке это
/// делает диагностику бесполезной: модель и пользователь видят мусор вместо
/// названия принтера или аудиоустройства.
#[cfg(windows)]
const UTF8_PREAMBLE: &str = "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $OutputEncoding = [System.Text.Encoding]::UTF8; ";

/// Собирает аргументы командной строки для запуска сценария.
#[cfg(windows)]
fn shell_command(command: &str) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("powershell.exe");
    let full = format!("{UTF8_PREAMBLE}{command}");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        &full,
    ]);
    cmd
}

/// Собирает аргументы командной строки для запуска сценария.
#[cfg(not(windows))]
fn shell_command(command: &str) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("sh");
    cmd.args(["-c", command]);
    cmd
}

/// Возвращает полный текст команды, который уйдёт оболочке.
///
/// Нужен проверкам, которые убеждаются, что настройка кодировки на месте.
pub fn debug_command_text(command: &str) -> String {
    #[cfg(windows)]
    {
        format!("{UTF8_PREAMBLE}{command}")
    }
    #[cfg(not(windows))]
    {
        command.to_owned()
    }
}

/// Выполняет команду и возвращает только её вывод.
///
/// Только для проверок: в рабочем коде используется `run_command`.
pub async fn debug_run_async(command: &str) -> Result<String, ExecError> {
    let outcome = run_command(command).await?;
    Ok(outcome.output)
}

/// Синхронный вариант для проверок.
pub fn debug_run(command: &str) -> Result<String, ExecError> {
    let rt = hbb_common::tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| ExecError::Spawn(e.to_string()))?;
    rt.block_on(debug_run_async(command))
}

/// Выполняет команду и снимает результат без привязки к реестру.
///
/// Используется там, где команда уже проверена вызывающей стороной —
/// например, управляемой машиной, сверившей запрос с шаблоном.
pub async fn run_command(command: &str) -> Result<ToolOutcome, ExecError> {
    // Последний барьер перед запуском процесса. В сборке без помощника ни одна
    // команда не выполняется, через какую бы точку входа её ни вызвали: это не
    // дублирование проверки выше, а её независимость от вызывающей стороны.
    #[cfg(not(feature = "ai-assistant"))]
    {
        let _ = command;
        return Err(ExecError::Denied(
            "помощник не входит в эту сборку".to_owned(),
        ));
    }
    #[cfg(feature = "ai-assistant")]
    {
    let mut cmd = shell_command(command);
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let child = cmd.spawn().map_err(|e| ExecError::Spawn(e.to_string()))?;
    let output = match tokio::time::timeout(
        std::time::Duration::from_secs(TOOL_TIMEOUT_SECS),
        child.wait_with_output(),
    )
    .await
    {
        Ok(Ok(output)) => output,
        Ok(Err(e)) => return Err(ExecError::Spawn(e.to_string())),
        Err(_) => {
            return Ok(ToolOutcome {
                tool: String::new(),
                tier: ActionTier::ReadOnly,
                exit_code: None,
                output: String::new(),
                truncated: false,
                timed_out: true,
            })
        }
    };
    let exit_code = output.status.code();
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.trim().is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str("stderr: ");
        text.push_str(stderr.trim());
    }
    let (output, truncated) = clamp_output(text);
    Ok(ToolOutcome {
        tool: String::new(),
        tier: ActionTier::ReadOnly,
        exit_code,
        output,
        truncated,
        timed_out: false,
    })
    }
}

/// Исполняет подготовленный инструмент и снимает результат.
///
/// Требование подтверждения проверяется до запуска: неодобренный вызов
/// немедленно возвращает ошибку и ничего не выполняет.
pub async fn execute(plan: &CallPlan) -> Result<ToolOutcome, ExecError> {
    if plan.needs_approval() {
        return Err(ExecError::Denied(
            "инструмент требует подтверждения перед исполнением".to_owned(),
        ));
    }
    let tool = plan.tool();
    let mut cmd = shell_command(plan.command());
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    {
        // Скрываем окно консоли, чтобы запуск не мешал пользователю.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let child = cmd.spawn().map_err(|e| ExecError::Spawn(e.to_string()))?;
    let output = match tokio::time::timeout(
        std::time::Duration::from_secs(TOOL_TIMEOUT_SECS),
        child.wait_with_output(),
    )
    .await
    {
        Ok(Ok(output)) => output,
        Ok(Err(e)) => return Err(ExecError::Spawn(e.to_string())),
        Err(_) => {
            log::warn!("AI assistant tool '{}' exceeded the time limit", tool.name);
            return Ok(ToolOutcome {
                tool: tool.name.to_owned(),
                tier: tool.tier,
                exit_code: None,
                output: String::new(),
                truncated: false,
                timed_out: true,
            });
        }
    };
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.trim().is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str("stderr: ");
        text.push_str(stderr.trim());
    }
    let exit_code = output.status.code();
    let (output, truncated) = clamp_output(text);
    Ok(ToolOutcome {
        tool: tool.name.to_owned(),
        tier: tool.tier,
        exit_code,
        output,
        truncated,
        timed_out: false,
    })
}

/// Исполняет инструмент целиком: подготовка, проверка, запуск.
pub async fn run(
    name: &str,
    args: &BTreeMap<String, String>,
    approved: bool,
) -> Result<ToolOutcome, ExecError> {
    // Защита на уровне ядра, а не только интерфейса: в сборке без помощника
    // ни один инструмент не выполняется, даже если его вызовут напрямую.
    // Скрытая кнопка — не защита; отказ должен быть здесь.
    #[cfg(not(feature = "ai-assistant"))]
    {
        let _ = (name, args, approved);
        return Err(ExecError::Denied(
            "помощник не входит в эту сборку".to_owned(),
        ));
    }
    #[cfg(feature = "ai-assistant")]
    {
        let plan = plan(name, args)?;
        if plan.needs_approval() && !approved {
            return Err(ExecError::Denied(format!(
                "инструмент '{}' требует подтверждения",
                plan.tool().name
            )));
        }
        execute(&plan).await
    }
}
