//! Уровни риска действий ИИ-помощника и решающая функция политики безопасности.
//!
//! Модель не получает права выполнять произвольный код. Каждый инструмент
//! заранее отнесён к уровню, который определяет, можно ли выполнить его
//! автоматически, требуется ли подтверждение человека или вызов запрещён.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Уровень риска действия, которое предлагает выполнить помощник.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionTier {
    /// Только чтение состояния: выполняется без подтверждения.
    ReadOnly,
    /// Обратимое изменение: выполняется со снимком состояния и проверкой.
    Reversible,
    /// Значимое изменение: только после подтверждения человеком.
    ConfirmRequired,
    /// Запрещено: вызов отклоняется.
    Forbidden,
}

impl ActionTier {
    /// Требует ли действие подтверждения перед исполнением.
    pub fn needs_approval(self) -> bool {
        matches!(self, Self::ConfirmRequired | Self::Forbidden)
    }

    /// Может ли действие исполняться автоматически.
    pub fn is_automatic(self) -> bool {
        matches!(self, Self::ReadOnly | Self::Reversible)
    }

    /// Допустимо ли действие в принципе.
    pub fn is_allowed(self) -> bool {
        !matches!(self, Self::Forbidden)
    }

    /// Нужен ли снимок состояния перед исполнением.
    pub fn needs_snapshot(self) -> bool {
        matches!(self, Self::Reversible | Self::ConfirmRequired)
    }
}

/// Результат проверки вызова инструмента политикой.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "decision", content = "reason")]
pub enum Decision {
    /// Выполнять можно сразу.
    Allowed,
    /// Выполнять только после подтверждения человеком.
    NeedsApproval,
    /// Выполнять нельзя; причина указана для журнала и интерфейса.
    Forbidden(String),
}

impl Decision {
    /// Разрешено ли выполнение без дополнительных условий.
    pub fn is_allowed(&self) -> bool {
        matches!(self, Self::Allowed)
    }

    /// Требуется ли подтверждение.
    pub fn needs_approval(&self) -> bool {
        matches!(self, Self::NeedsApproval)
    }

    /// Запрещён ли вызов.
    pub fn is_forbidden(&self) -> bool {
        matches!(self, Self::Forbidden(_))
    }
}

/// Символы, недопустимые в значении аргумента инструмента.
///
/// Значения подставляются в шаблон команды, поэтому управляющие символы
/// оболочки запрещены: иначе модель могла бы склеить вторую команду.
const FORBIDDEN_ARG_CHARS: &[char] = &[
    ';', '|', '&', '$', '`', '\n', '\r', '<', '>', '(', ')', '{', '}', '[', ']', '*', '?', '!',
    '%', '^', '"', '\'', '\\',
];

/// Проверяет значение аргумента на попытку подмешать синтаксис оболочки.
pub fn is_safe_arg(value: &str) -> bool {
    if value.is_empty() || value.len() > 512 {
        return false;
    }
    if value.contains("..") {
        return false;
    }
    !value.chars().any(|c| FORBIDDEN_ARG_CHARS.contains(&c) || c.is_control())
}

/// Проверяет набор аргументов перед подстановкой в шаблон.
pub fn check_args(args: &BTreeMap<String, String>) -> Result<(), String> {
    for (key, value) in args {
        if !is_safe_arg(value) {
            return Err(format!("Недопустимое значение аргумента '{key}'"));
        }
    }
    Ok(())
}
