//! Хранение ключей доступа пользователя (модель «свой ключ»).
//!
//! Ключ вводит сам пользователь в настройках клиента, и он остаётся на его
//! компьютере. Это снимает целый класс вопросов: мы не храним чужие ключи, не
//! платим за обращения и не выступаем посредником в передаче данных. Выбор
//! сервиса и ответственность за него остаются за пользователем.
//!
//! Правила обращения с ключом:
//! - ключ никогда не попадает в журнал и не показывается целиком в интерфейсе;
//! - ключи хранятся отдельно для каждого сервиса, поэтому смена провайдера не
//!   заставляет вводить ключ заново;
//! - пустой ключ означает «не настроено», а не ошибку.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Сколько первых символов ключа остаётся видимыми при показе.
const VISIBLE_PREFIX: usize = 4;

/// Набор ключей пользователя по сервисам.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Credentials {
    /// Ключи по идентификатору профиля сервиса.
    keys: BTreeMap<String, String>,
}

impl Credentials {
    /// Пустой набор.
    pub fn new() -> Self {
        Self::default()
    }

    /// Сохраняет ключ для сервиса.
    ///
    /// Пустое значение удаляет запись: так пользователь может отказаться от
    /// сервиса, не оставляя мусора в настройках.
    pub fn set(&mut self, preset_id: &str, key: &str) {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            self.keys.remove(preset_id);
        } else {
            self.keys.insert(preset_id.to_owned(), trimmed.to_owned());
        }
    }

    /// Возвращает ключ для сервиса.
    pub fn get(&self, preset_id: &str) -> Option<&str> {
        self.keys.get(preset_id).map(String::as_str)
    }

    /// Есть ли ключ для сервиса.
    pub fn has(&self, preset_id: &str) -> bool {
        self.get(preset_id).is_some_and(|k| !k.is_empty())
    }

    /// Удаляет ключ сервиса.
    pub fn remove(&mut self, preset_id: &str) -> bool {
        self.keys.remove(preset_id).is_some()
    }

    /// Число сохранённых ключей.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Пуст ли набор.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Идентификаторы сервисов, для которых есть ключ.
    pub fn configured(&self) -> Vec<&str> {
        self.keys.keys().map(String::as_str).collect()
    }

    /// Представление набора с закрытыми ключами — для журнала и отчётов.
    ///
    /// Возвращаются только имена сервисов и маски: сам ключ не раскрывается
    /// даже случайно.
    pub fn describe(&self) -> String {
        if self.keys.is_empty() {
            return "ключи не заданы".to_owned();
        }
        self.keys
            .iter()
            .map(|(id, key)| format!("{id}={}", mask(key)))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Скрывает ключ, оставляя узнаваемое начало.
///
/// Пользователь должен понимать, какой ключ введён, но не иметь возможности
/// прочитать его целиком на чужом экране.
pub fn mask(key: &str) -> String {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= VISIBLE_PREFIX {
        // Короткое значение не маскируется частично: иначе видно почти всё.
        return "•".repeat(chars.len().max(4));
    }
    let head: String = chars[..VISIBLE_PREFIX].iter().collect();
    format!("{head}{}", "•".repeat(4))
}

/// Проверяет ключ перед сохранением.
///
/// Намеренно не проверяется формат конкретного сервиса: он меняется, и
/// отказ «ключ выглядит неправильно» только мешал бы. Проверяется лишь то,
/// что значение пригодно к отправке в заголовке.
pub fn validate_key(key: &str) -> Result<(), String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Err("Ключ пуст".to_owned());
    }
    if trimmed.len() > 4096 {
        return Err("Ключ слишком длинный".to_owned());
    }
    if trimmed.chars().any(|c| c.is_control() || c == '\n' || c == '\r') {
        return Err("Ключ содержит недопустимые символы".to_owned());
    }
    Ok(())
}

/// Напоминание пользователю о том, куда уходят данные.
///
/// Показывается рядом с полем ввода ключа: выбор сервиса — это выбор того,
/// кому доверяются данные о компьютере.
pub fn ownership_notice(is_local: bool) -> &'static str {
    if is_local {
        "Модель работает на этом компьютере: данные никуда не отправляются."
    } else {
        "Ключ ваш и хранится только на этом компьютере. Данные диагностики \
         уходят в выбранный вами сервис — мы не храним их и не платим за обращения."
    }
}
