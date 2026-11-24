//! Готовые профили подключения к провайдерам моделей.
//!
//! Пользователь выбирает сервис из списка и указывает ключ, а не собирает
//! адрес вручную. Профиль описывает точку подключения, модель по умолчанию
//! и особенности авторизации.
//!
//! Часть российских сервисов требует не статического ключа, а получения
//! токена по OAuth; для них в описании указано, что нужен адаптер. Такой
//! профиль задаёт адрес и модель, но получение токена выполняется отдельно.

use serde::{Deserialize, Serialize};

/// Способ авторизации, принятый у провайдера.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthKind {
    /// Ключ передаётся как есть в заголовке Authorization.
    StaticKey,
    /// Требуется получить токен по OAuth; одного ключа недостаточно.
    OAuthToken,
    /// Авторизация не требуется: модель работает локально.
    None,
}

/// Готовый профиль подключения.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderPreset {
    /// Идентификатор профиля для настроек.
    pub id: &'static str,
    /// Название для интерфейса.
    pub title: &'static str,
    /// Базовый адрес OpenAI-совместимой точки.
    pub base_url: &'static str,
    /// Модель, предлагаемая по умолчанию.
    pub default_model: &'static str,
    /// Способ авторизации.
    pub auth: AuthKind,
    /// Работает ли модель в контуре пользователя.
    pub is_local: bool,
    /// Особенность, о которой нужно предупредить пользователя.
    pub note: &'static str,
}

/// Профили, предлагаемые в настройках.
///
/// Сначала идут локальные варианты: они не отправляют данные наружу и не
/// требуют оплаты за обращения.
pub const PRESETS: &[ProviderPreset] = &[
    ProviderPreset {
        id: "ollama",
        title: "Ollama (локально)",
        base_url: "http://127.0.0.1:11434/v1",
        default_model: "qwen3.5:4b",
        auth: AuthKind::None,
        is_local: true,
        note: "Данные не покидают компьютер. Требуется установленный Ollama.",
    },
    ProviderPreset {
        id: "llamacpp",
        title: "llama.cpp (локально)",
        base_url: "http://127.0.0.1:8080/v1",
        default_model: "qwen3.5-4b",
        auth: AuthKind::None,
        is_local: true,
        note: "Встроенный сервер модели. Работает без сети.",
    },
    ProviderPreset {
        id: "gigachat",
        title: "GigaChat",
        base_url: "https://gigachat.devices.sberbank.ru/api/v1",
        default_model: "GigaChat-2-Pro",
        auth: AuthKind::OAuthToken,
        is_local: false,
        note: "Оплата в рублях, данные в контуре РФ. Нужен токен по OAuth.",
    },
    ProviderPreset {
        id: "yandexgpt",
        title: "YandexGPT",
        base_url: "https://llm.api.cloud.yandex.net/v1",
        default_model: "yandexgpt-5.1-pro",
        auth: AuthKind::OAuthToken,
        is_local: false,
        note: "Оплата в рублях, данные в контуре РФ. Нужен ключ сервисного аккаунта.",
    },
    ProviderPreset {
        id: "cloudru",
        title: "cloud.ru Foundation Models",
        base_url: "https://foundation-models.api.cloud.ru/v1",
        default_model: "deepseek-v3",
        auth: AuthKind::StaticKey,
        is_local: false,
        note: "Российская площадка, оплата в рублях.",
    },
    ProviderPreset {
        id: "deepseek",
        title: "DeepSeek",
        base_url: "https://api.deepseek.com/v1",
        default_model: "deepseek-flash",
        auth: AuthKind::StaticKey,
        is_local: false,
        note: "Низкая цена за токены. Данные обрабатываются вне РФ.",
    },
    ProviderPreset {
        id: "openai",
        title: "OpenAI",
        base_url: "https://api.openai.com/v1",
        default_model: "gpt-5-mini",
        auth: AuthKind::StaticKey,
        is_local: false,
        note: "Оплата и доступ из РФ затруднены.",
    },
    ProviderPreset {
        id: "custom",
        title: "Другой сервис",
        base_url: "",
        default_model: "",
        auth: AuthKind::StaticKey,
        is_local: false,
        note: "Адрес и модель задаются вручную.",
    },
];

/// Находит профиль по идентификатору.
pub fn find(id: &str) -> Option<&'static ProviderPreset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// Идентификаторы всех профилей.
pub fn ids() -> Vec<&'static str> {
    PRESETS.iter().map(|p| p.id).collect()
}

/// Профиль, предлагаемый по умолчанию: локальная модель без отправки данных.
pub fn default_preset() -> &'static ProviderPreset {
    &PRESETS[0]
}

/// Проверяет, что профиль пригоден к использованию как есть.
///
/// Профиль со статическим ключом и непустым адресом готов сразу; профиль с
/// OAuth требует отдельного получения токена, поэтому помечается как
/// требующий настройки.
pub fn readiness(preset: &ProviderPreset, api_key_present: bool) -> Result<(), String> {
    if preset.base_url.is_empty() {
        return Err("Укажите адрес сервиса".to_owned());
    }
    if preset.default_model.is_empty() {
        return Err("Укажите имя модели".to_owned());
    }
    match preset.auth {
        AuthKind::None => Ok(()),
        AuthKind::StaticKey if api_key_present => Ok(()),
        AuthKind::StaticKey => Err("Укажите ключ доступа".to_owned()),
        AuthKind::OAuthToken if api_key_present => {
            Err("Сервис требует токен по OAuth, одного ключа недостаточно".to_owned())
        }
        AuthKind::OAuthToken => Err("Требуется получение токена по OAuth".to_owned()),
    }
}
