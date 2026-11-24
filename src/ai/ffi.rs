//! Точки входа помощника для интерфейса.
//!
//! Панель в окне сессии вызывает эти функции: они собирают данные для показа
//! и передают решения пользователя обратно. Логика остаётся в модуле `ai`;
//! здесь только тонкий слой перевода между интерфейсом и ядром.
//!
//! Собирается только вместе с помощником, поэтому обычная сборка остаётся
//! прежней программой удалённой поддержки.

use super::agent::{Agent, Step};
use super::credentials::{self, Credentials};
use super::presets;
use super::remote::RemoteResponse;
use super::session::SessionMode;
use super::settings;
use super::voice::{Transcription, VoiceConfig, VoiceSession};
use hbb_common::log;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

/// Текущий диалог с помощником. Один на приложение: помощник ведёт
/// пользователя по одной проблеме за раз, а несколько одновременных
/// диалогов только запутали бы подтверждения.
fn session() -> &'static Arc<Mutex<Option<Agent>>> {
    static SESSION: OnceLock<Arc<Mutex<Option<Agent>>>> = OnceLock::new();
    SESSION.get_or_init(|| Arc::new(Mutex::new(None)))
}

/// Запись голоса.
fn voice() -> &'static Arc<Mutex<VoiceSession>> {
    static VOICE: OnceLock<Arc<Mutex<VoiceSession>>> = OnceLock::new();
    VOICE.get_or_init(|| Arc::new(Mutex::new(VoiceSession::new(VoiceConfig::default()))))
}

/// Сведения о помощнике для интерфейса: включён ли, режим, куда уходят данные.
pub fn ai_status() -> String {
    let config = settings::load_model_config();
    let mode = settings::load_mode();
    let voice = voice().lock().map(|v| v.config().enabled).unwrap_or(false);
    serde_json::json!({
        // offered — предлагается ли помощник в этой сборке (возможность сборки),
        // enabled — настроена ли модель. Это разные вещи: помощник может быть
        // собран, но не настроен, и тогда он ничего не делает.
        "offered": cfg!(feature = "ai-assistant"),
        "enabled": config.is_enabled(),
        "mode": if mode.allows_changes() { "repair" } else { "advice" },
        "local": !config.leaves_device(),
        "voice": voice,
        "remoteAllowed": settings::remote_allowed(),
    })
    .to_string()
}

/// Список сервисов для выпадающего списка в настройках.
///
/// Для каждого указано, нужен ли ключ и работает ли он на этом компьютере:
/// пользователь должен понимать, куда уйдут данные о его компьютере.
pub fn ai_providers() -> String {
    let creds = load_credentials();
    let list: Vec<serde_json::Value> = presets::PRESETS
        .iter()
        .map(|p| {
            serde_json::json!({
                "id": p.id,
                "title": p.title,
                "model": p.default_model,
                "local": p.is_local,
                "needsKey": needs_key(p),
                "note": p.note,
                "configured": creds.has(p.id),
            })
        })
        .collect();
    serde_json::Value::Array(list).to_string()
}

/// Нужен ли сервису ключ доступа.
fn needs_key(preset: &presets::ProviderPreset) -> bool {
    !matches!(preset.auth, presets::AuthKind::None)
}

/// Сохраняет ключ пользователя для сервиса.
pub fn ai_set_key(preset_id: String, key: String) -> String {
    if let Err(e) = credentials::validate_key(&key) {
        return serde_json::json!({ "ok": false, "error": e }).to_string();
    }
    let mut creds = load_credentials();
    creds.set(&preset_id, &key);
    save_credentials(&creds);
    serde_json::json!({
        "ok": true,
        // Ключ никогда не возвращается целиком: интерфейсу достаточно маски.
        "masked": credentials::mask(creds.get(&preset_id).unwrap_or_default()),
    })
    .to_string()
}

/// Удаляет ключ сервиса.
pub fn ai_remove_key(preset_id: String) -> String {
    let mut creds = load_credentials();
    let removed = creds.remove(&preset_id);
    save_credentials(&creds);
    serde_json::json!({ "ok": true, "removed": removed }).to_string()
}

/// Показывает, какие ключи заданы, не раскрывая их.
pub fn ai_keys_overview() -> String {
    let creds = load_credentials();
    serde_json::json!({
        "configured": creds.configured(),
        "total": creds.len(),
        "description": creds.describe(),
    })
    .to_string()
}

/// Напоминание о том, куда уходят данные для выбранного сервиса.
pub fn ai_ownership_notice(preset_id: String) -> String {
    match presets::find(&preset_id) {
        Some(p) => credentials::ownership_notice(p.is_local).to_owned(),
        None => String::new(),
    }
}

/// Начинает разбор жалобы: распознаёт проблему и возвращает план проверок.
///
/// Изменения не выполняются: интерфейс показывает план пользователю.
pub fn ai_start(complaint: String) -> String {
    let (config, mode) = settings::load();
    let mut agent = Agent::new(config, mode);
    let result = match agent.diagnose_requests(&complaint) {
        Ok(requests) => {
            let tools: Vec<serde_json::Value> = requests
                .iter()
                .map(|r| serde_json::json!({ "tool": r.tool, "tier": format!("{:?}", r.tier) }))
                .collect();
            serde_json::json!({
                "kind": "planned",
                "scenario": agent.scenario().title(),
                "tools": tools,
                "total": requests.len(),
            })
        }
        Err(Step::Clarify { question, scenario }) => serde_json::json!({
            "kind": "clarify",
            "scenario": scenario,
            "question": question,
        }),
        Err(other) => serde_json::json!({ "kind": "error", "detail": format!("{other:?}") }),
    };
    if let Ok(mut guard) = session().lock() {
        *guard = Some(agent);
    }
    result.to_string()
}

/// Принимает результаты проверок, выполненных на управляемой машине.
pub fn ai_accept_findings(responses_json: String) -> String {
    let responses: Vec<RemoteResponse> = match serde_json::from_str(&responses_json) {
        Ok(v) => v,
        Err(e) => return serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
    };
    let mut guard = match session().lock() {
        Ok(g) => g,
        Err(e) => return serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
    };
    let Some(agent) = guard.as_mut() else {
        return serde_json::json!({ "ok": false, "error": "Разбор не начат" }).to_string();
    };
    match agent.accept_findings(&responses) {
        Step::Diagnosed { scenario, findings } => {
            let list: Vec<serde_json::Value> = findings
                .iter()
                .map(|f| {
                    serde_json::json!({
                        "tool": f.tool,
                        "success": f.success,
                        "output": f.output,
                    })
                })
                .collect();
            serde_json::json!({
                "ok": true,
                "scenario": scenario,
                "findings": list,
            })
            .to_string()
        }
        other => serde_json::json!({ "ok": false, "step": format!("{other:?}") }).to_string(),
    }
}

/// Готовит изменение. Возвращает запрос к управляемой машине либо просьбу
/// о подтверждении — интерфейс показывает её пользователю.
pub fn ai_prepare_repair(tool: String, approved: bool) -> String {
    let mut guard = match session().lock() {
        Ok(g) => g,
        Err(e) => return serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
    };
    let Some(agent) = guard.as_mut() else {
        return serde_json::json!({ "ok": false, "error": "Разбор не начат" }).to_string();
    };
    let args = BTreeMap::new();
    match agent.repair_request(&tool, &args, approved) {
        Ok(Ok(request)) => serde_json::json!({
            "ok": true,
            "kind": "request",
            "payload": request.encode(),
            "tool": request.tool,
        })
        .to_string(),
        Ok(Err(Step::Proposed {
            tool,
            command,
            undo,
            ..
        })) => serde_json::json!({
            "ok": true,
            "kind": "confirm",
            "tool": tool,
            "command": command,
            "undo": undo.map(|u| u.description),
        })
        .to_string(),
        Ok(Err(other)) => serde_json::json!({ "ok": false, "step": format!("{other:?}") }).to_string(),
        Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
    }
}

/// Сообщает итог починки, выполненной на управляемой машине.
pub fn ai_accept_repair(response_json: String) -> String {
    let response: RemoteResponse = match serde_json::from_str(&response_json) {
        Ok(v) => v,
        Err(e) => return serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
    };
    let mut guard = match session().lock() {
        Ok(g) => g,
        Err(e) => return serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
    };
    let Some(agent) = guard.as_mut() else {
        return serde_json::json!({ "ok": false, "error": "Разбор не начат" }).to_string();
    };
    match agent.accept_repair(&response, None) {
        Step::Repaired {
            verified_ok, detail, ..
        } => serde_json::json!({
            "ok": true,
            "verified": verified_ok,
            "detail": detail,
        })
        .to_string(),
        Step::Failed { detail, .. } => {
            serde_json::json!({ "ok": false, "error": detail }).to_string()
        }
        other => serde_json::json!({ "ok": false, "step": format!("{other:?}") }).to_string(),
    }
}

/// Подсказывает проверенные ранее действия для текущей проблемы.
pub fn ai_suggestions() -> String {
    let guard = match session().lock() {
        Ok(g) => g,
        Err(e) => return serde_json::json!({ "error": e.to_string() }).to_string(),
    };
    let Some(agent) = guard.as_ref() else {
        return "[]".to_owned();
    };
    let list: Vec<serde_json::Value> = agent
        .suggest()
        .iter()
        .map(|s| {
            serde_json::json!({
                "tool": s.tool,
                "helped": s.helped,
                "failed": s.failed,
                "rate": s.success_rate(),
            })
        })
        .collect();
    serde_json::Value::Array(list).to_string()
}

/// Завершает разбор.
pub fn ai_reset() {
    if let Ok(mut guard) = session().lock() {
        *guard = None;
    }
}

/// Список инструментов для выбранного режима.
pub fn ai_tools(mode: String) -> String {
    let mode = if mode == "repair" {
        SessionMode::Repair
    } else {
        SessionMode::Advice
    };
    let list: Vec<serde_json::Value> = super::registry::TOOLS
        .iter()
        .filter(|t| mode.allows_changes() || t.tier == super::tier::ActionTier::ReadOnly)
        .map(|t| {
            serde_json::json!({
                "name": t.name,
                "tier": format!("{:?}", t.tier),
                "summary": t.summary,
            })
        })
        .collect();
    serde_json::Value::Array(list).to_string()
}

/// Включает или выключает запись голоса.
pub fn ai_voice_enable(enabled: bool) -> String {
    let mut guard = match voice().lock() {
        Ok(g) => g,
        Err(e) => return serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
    };
    let config = VoiceConfig {
        enabled,
        ..guard.config().clone()
    };
    *guard = VoiceSession::new(config);
    serde_json::json!({ "ok": true, "enabled": enabled }).to_string()
}

/// Начинает запись голоса.
pub fn ai_voice_start() -> String {
    let mut guard = match voice().lock() {
        Ok(g) => g,
        Err(e) => return serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
    };
    match guard.start() {
        Ok(()) => serde_json::json!({ "ok": true, "state": "recording" }).to_string(),
        Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
    }
}

/// Останавливает запись и переходит к распознаванию.
pub fn ai_voice_stop() -> String {
    let mut guard = match voice().lock() {
        Ok(g) => g,
        Err(e) => return serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
    };
    match guard.stop() {
        Ok(()) => serde_json::json!({ "ok": true, "state": "recognizing" }).to_string(),
        Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
    }
}

/// Принимает распознанный текст.
///
/// Распознавание выполняет клиент; сюда приходит готовый текст, который идёт
/// в тот же разбор жалобы, что и напечатанный.
pub fn ai_voice_finish(text: String, confidence: f64) -> String {
    let mut guard = match voice().lock() {
        Ok(g) => g,
        Err(e) => return serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
    };
    let transcription = Transcription::with_confidence(text, confidence as f32);
    match guard.finish(&transcription) {
        Ok(text) => serde_json::json!({
            "ok": true,
            "text": text,
            "reliable": transcription.is_reliable(0.6),
        })
        .to_string(),
        Err(e) => serde_json::json!({ "ok": false, "error": e }).to_string(),
    }
}

/// Отмечает неудачу распознавания речи.
pub fn ai_voice_fail() -> String {
    if let Ok(mut guard) = voice().lock() {
        guard.fail();
    }
    "{\"ok\":true}".to_owned()
}

/// Текущее состояние записи голоса.
pub fn ai_voice_state() -> String {
    match voice().lock() {
        Ok(g) => serde_json::json!({
            "state": format!("{:?}", g.state()),
            "enabled": g.config().enabled,
            "elapsed": g.elapsed_seconds(),
            "max": g.config().max_seconds,
        })
        .to_string(),
        Err(e) => serde_json::json!({ "error": e.to_string() }).to_string(),
    }
}

/// Показывает, куда пойдёт запись голоса.
pub fn ai_voice_notice() -> String {
    let leaves_device = voice()
        .lock()
        .map(|v| v.config().leaves_device())
        .unwrap_or(false);
    credentials::ownership_notice(!leaves_device).to_owned()
}

/// Загружает ключи пользователя из настроек.
fn load_credentials() -> Credentials {
    let json = hbb_common::config::LocalConfig::get_option(super::settings::OPTION_AI_KEYS);
    if json.is_empty() {
        return Credentials::new();
    }
    match serde_json::from_str(&json) {
        Ok(creds) => creds,
        Err(e) => {
            log::warn!("AI assistant: failed to read stored keys: {e}");
            Credentials::new()
        }
    }
}

/// Сохраняет ключи пользователя в настройках.
fn save_credentials(creds: &Credentials) {
    match serde_json::to_string(creds) {
        Ok(json) => {
            let key = super::settings::OPTION_AI_KEYS.to_owned();
            hbb_common::config::LocalConfig::set_option(key, json);
        }
        Err(e) => log::warn!("AI assistant: failed to serialize keys: {e}"),
    }
}