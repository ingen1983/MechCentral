//! Чтение настроек ИИ-помощника из локальной конфигурации.
//!
//! Помощник выключен, пока пользователь явно не задал поставщика модели.
//! Отправка данных за пределы устройства требует отдельного согласия: одного
//! указания внешнего адреса недостаточно.

use super::provider::ModelConfig;
use super::session::SessionMode;
use base::config::keys;
use hbb_common::config::LocalConfig;

/// Режим помощника по умолчанию.
pub const DEFAULT_MODE: SessionMode = SessionMode::Advice;

/// Ключ настроек, под которым хранятся ключи пользователя.
///
/// Повторяет объявление из общего набора ключей: модуль помощника должен
/// собираться и тогда, когда общий набор ещё не обновлён.
pub const OPTION_AI_KEYS: &str = "ai-keys";

/// Читает режим работы из настроек.
///
/// Неизвестное или пустое значение трактуется как «совет»: он не меняет
/// компьютер, поэтому безопасен как значение по умолчанию.
pub fn load_mode() -> SessionMode {
    match LocalConfig::get_option(keys::OPTION_AI_MODE).as_str() {
        "repair" => SessionMode::Repair,
        _ => DEFAULT_MODE,
    }
}

/// Признак того, что пользователь разрешил отправку данных в внешний сервис.
pub fn remote_allowed() -> bool {
    LocalConfig::get_option(keys::OPTION_AI_ALLOW_REMOTE) == "Y"
}

/// Собирает настройки модели из локальной конфигурации.
///
/// Внешний сервис включается только при явном согласии; иначе настройки
/// считаются выключенными, и помощник не выполняет сетевых запросов.
pub fn load_model_config() -> ModelConfig {
    let provider = LocalConfig::get_option(keys::OPTION_AI_PROVIDER);
    let base_url = LocalConfig::get_option(keys::OPTION_AI_BASE_URL);
    let model = LocalConfig::get_option(keys::OPTION_AI_MODEL);
    match provider.as_str() {
        "local" if !base_url.is_empty() && !model.is_empty() => ModelConfig::Local { base_url, model },
        "remote" if !base_url.is_empty() && !model.is_empty() && remote_allowed() => {
            ModelConfig::Remote {
                base_url,
                model,
                api_key: LocalConfig::get_option(keys::OPTION_AI_API_KEY),
            }
        }
        _ => ModelConfig::Disabled,
    }
}

/// Собирает настройки и режим одной операцией.
pub fn load() -> (ModelConfig, SessionMode) {
    (load_model_config(), load_mode())
}
