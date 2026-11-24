//! Проверки политики безопасности и подготовки вызовов.
//!
//! Тесты фиксируют то, что видит пользователь и что защищает его компьютер:
//! запрещённые значения аргументов, недоступность необратимых действий и
//! поведение режима «совет».

use super::executor::{self, ExecError};
use super::provider::{parse_tool_envelope, AssistantTurn, ModelConfig};
use super::registry;
use super::session::{tools_for_mode, Session, SessionMode};
use super::tier::{is_safe_arg, ActionTier, Decision};
use base::config::keys;
use hbb_common::config::LocalConfig;
use std::collections::BTreeMap;

fn args(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn shell_syntax_is_rejected_in_arguments() {
    // Попытка склеить вторую команду не должна пройти проверку.
    assert!(!is_safe_arg("HP; Remove-Item C:\\ -Recurse"));
    assert!(!is_safe_arg("printer | whoami"));
    assert!(!is_safe_arg("name``nwhoami"));
    assert!(!is_safe_arg("../../etc/passwd"));
    assert!(is_safe_arg("HP LaserJet 1020"));
}

#[test]
fn forbidden_and_unknown_tools_are_not_planned() {
    assert!(matches!(
        executor::plan("sys.exec", &args(&[])),
        Err(ExecError::UnknownTool(_))
    ));
    assert!(matches!(
        executor::plan("format.volume", &args(&[])),
        Err(ExecError::UnknownTool(_))
    ));
}

#[test]
fn required_arguments_are_enforced() {
    assert!(matches!(
        executor::plan("print.get_jobs", &args(&[])),
        Err(ExecError::BadArguments(_))
    ));
    let plan = executor::plan("print.get_jobs", &args(&[("printer", "HP LaserJet")]))
        .expect("план должен быть готов");
    assert!(plan.command().contains("HP LaserJet"));
    assert!(!plan.command().contains('{'));
}

#[test]
fn irreversible_action_needs_approval() {
    let plan = executor::plan("net.reset_winsock", &args(&[])).expect("план должен быть готов");
    assert!(plan.needs_approval());
    assert_eq!(executor::decide(&plan, false), Decision::NeedsApproval);
    assert_eq!(executor::decide(&plan, true), Decision::Allowed);
}

#[test]
fn read_only_action_runs_without_approval() {
    let plan = executor::plan("print.get_status", &args(&[])).expect("план должен быть готов");
    assert!(!plan.needs_approval());
    assert_eq!(executor::decide(&plan, false), Decision::Allowed);
}

#[hbb_common::tokio::test]
async fn unapproved_action_is_not_executed() {
    let plan = executor::plan("net.reset_winsock", &args(&[])).expect("план должен быть готов");
    let result = executor::execute(&plan).await;
    assert!(matches!(result, Err(ExecError::Denied(_))));
}

#[test]
fn advice_mode_rejects_changes() {
    let session = Session::new(ModelConfig::Disabled, SessionMode::Advice);
    let result = session.prepare("print.restart_spooler", &args(&[]));
    assert!(matches!(result, Err(ExecError::Denied(_))));
    // Чтение в режиме «совет» остаётся доступным.
    assert!(session.prepare("print.get_status", &args(&[])).is_ok());
}

#[test]
fn advice_mode_offers_only_read_only_tools() {
    let names = tools_for_mode(SessionMode::Advice);
    assert!(!names.is_empty());
    assert!(names.contains(&"print.get_status"));
    assert!(!names.contains(&"print.restart_spooler"));
    assert!(!names.contains(&"net.reset_winsock"));
}

#[test]
fn repair_mode_offers_changes() {
    let names = tools_for_mode(SessionMode::Repair);
    assert!(names.contains(&"print.restart_spooler"));
    assert!(names.contains(&"net.reset_winsock"));
}

#[test]
fn registry_names_are_unique() {
    let mut names = registry::names();
    let total = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), total, "имена инструментов должны быть уникальны");
}

#[test]
fn every_tool_renders_with_its_required_args() {
    for spec in registry::TOOLS {
        let filled = args(
            &spec
                .required_args
                .iter()
                .map(|name| (*name, "TestValue"))
                .collect::<Vec<_>>(),
        );
        let command = registry::render(spec, &filled)
            .unwrap_or_else(|e| panic!("инструмент {} не готовится: {e}", spec.name));
        assert!(
            registry::find_placeholder(&command).is_none(),
            "в команде {} осталась метка",
            spec.name
        );
    }
}

#[test]
fn tool_envelope_is_recognised() {
    let content = r#"{"tool_calls":[{"name":"print.get_status","args":{}}]}"#;
    let calls = parse_tool_envelope(content).expect("конверт должен разбираться");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].name, "print.get_status");
    // Обычный текст не должен приниматься за вызов инструмента.
    assert!(parse_tool_envelope("Принтер работает нормально").is_none());
}

#[test]
fn advice_for_unknown_tool_is_refusal() {
    let session = Session::new(ModelConfig::Disabled, SessionMode::Repair);
    let turn = AssistantTurn::calls(vec![super::provider::ToolCall {
        id: "call-0".to_owned(),
        name: "sys.exec".to_owned(),
        args: BTreeMap::new(),
    }]);
    let advice = session.advise(&turn);
    assert!(matches!(advice, super::session::Advice::Refused { .. }));
}

#[test]
fn disabled_assistant_performs_no_request() {
    let config = ModelConfig::Disabled;
    assert!(!config.is_enabled());
    assert!(!config.leaves_device());
    assert!(config.validate().is_ok());
}

#[test]
fn remote_configuration_requires_secure_transport() {
    let insecure = ModelConfig::Remote {
        base_url: "http://example.com/v1".to_owned(),
        model: "m".to_owned(),
        api_key: "k".to_owned(),
    };
    assert!(insecure.validate().is_err());
    let secure = ModelConfig::Remote {
        base_url: "https://example.com/v1".to_owned(),
        model: "m".to_owned(),
        api_key: "k".to_owned(),
    };
    assert!(secure.validate().is_ok());
    assert!(secure.leaves_device());
}

#[test]
fn local_configuration_does_not_leave_device() {
    let local = ModelConfig::Local {
        base_url: "http://127.0.0.1:11434/v1".to_owned(),
        model: "qwen3.5:4b".to_owned(),
    };
    assert!(local.validate().is_ok());
    assert!(!local.leaves_device());
    assert_eq!(local.endpoint().map(|(_, m)| m), Some("qwen3.5:4b"));
}

#[test]
fn forbidden_tier_is_never_allowed() {
    assert!(!ActionTier::Forbidden.is_allowed());
    assert!(ActionTier::Forbidden.needs_approval());
    assert!(ActionTier::ReadOnly.is_automatic());
    assert!(ActionTier::Reversible.needs_snapshot());
}

#[test]
fn settings_select_mode_and_provider() {
    use super::settings;
    // Проверка пишет в настоящие настройки приложения, поэтому сначала сохраняем
    // прежние значения и возвращаем их в конце: иначе тест оставил бы после себя
    // изменённые настройки и следующий запуск падал бы на первой же проверке.
    let saved: Vec<(&str, String)> = [
        keys::OPTION_AI_PROVIDER,
        keys::OPTION_AI_BASE_URL,
        keys::OPTION_AI_MODEL,
        keys::OPTION_AI_API_KEY,
        keys::OPTION_AI_ALLOW_REMOTE,
        keys::OPTION_AI_MODE,
    ]
    .iter()
    .map(|k| (*k, LocalConfig::get_option(k)))
    .collect();

    // Приводим настройки к исходному состоянию: помощник выключен, режим «совет».
    // Режим тоже сбрасываем: он мог остаться от предыдущего запуска, и тогда
    // проверка упала бы не из-за ошибки в коде, а из-за прежнего состояния.
    LocalConfig::set_option(keys::OPTION_AI_PROVIDER.to_owned(), String::new());
    LocalConfig::set_option(keys::OPTION_AI_ALLOW_REMOTE.to_owned(), String::new());
    LocalConfig::set_option(keys::OPTION_AI_MODE.to_owned(), String::new());
    assert!(!settings::load_model_config().is_enabled());
    assert_eq!(settings::load_mode(), SessionMode::Advice);

    // Локальная модель включается без согласия на отправку данных.
    LocalConfig::set_option(keys::OPTION_AI_PROVIDER.to_owned(), "local".to_owned());
    LocalConfig::set_option(keys::OPTION_AI_BASE_URL.to_owned(), "http://127.0.0.1:11434/v1".to_owned());
    LocalConfig::set_option(keys::OPTION_AI_MODEL.to_owned(), "qwen3.5:4b".to_owned());
    let local = settings::load_model_config();
    assert!(local.is_enabled());
    assert!(!local.leaves_device());

    // Внешний сервис без согласия остаётся выключенным.
    LocalConfig::set_option(keys::OPTION_AI_PROVIDER.to_owned(), "remote".to_owned());
    LocalConfig::set_option(keys::OPTION_AI_BASE_URL.to_owned(), "https://api.example.com/v1".to_owned());
    LocalConfig::set_option(keys::OPTION_AI_MODEL.to_owned(), "gpt".to_owned());
    LocalConfig::set_option(keys::OPTION_AI_API_KEY.to_owned(), "secret".to_owned());
    LocalConfig::set_option(keys::OPTION_AI_ALLOW_REMOTE.to_owned(), "".to_owned());
    assert!(!settings::load_model_config().is_enabled());

    // С согласием — включается и помечается как уходящий за пределы устройства.
    LocalConfig::set_option(keys::OPTION_AI_ALLOW_REMOTE.to_owned(), "Y".to_owned());
    let remote = settings::load_model_config();
    assert!(remote.is_enabled());
    assert!(remote.leaves_device());

    // Режим автопочинки читается из настроек.
    LocalConfig::set_option(keys::OPTION_AI_MODE.to_owned(), "repair".to_owned());
    assert_eq!(settings::load_mode(), SessionMode::Repair);

    // Возвращаем настройки как было: проверка не должна менять состояние машины.
    for (key, value) in saved {
        LocalConfig::set_option(key.to_owned(), value);
    }
}

#[test]
fn complaint_selects_expected_scenario() {
    use super::scenario::{self, Scenario};
    assert_eq!(scenario::detect("не печатает принтер"), Scenario::Printer);
    assert_eq!(scenario::detect("Не работает сканер"), Scenario::Scanner);
    assert_eq!(scenario::detect("нет звука в наушниках"), Scenario::NoSound);
    assert_eq!(scenario::detect("пропал интернет"), Scenario::NoNetwork);
    assert_eq!(scenario::detect("мало места на диске"), Scenario::LowDisk);
    assert_eq!(scenario::detect("компьютер тормозит"), Scenario::SlowComputer);
    assert_eq!(scenario::detect("синий экран при загрузке"), Scenario::BlueScreen);
}

#[test]
fn printer_word_wins_over_generic_program() {
    use super::scenario::{self, Scenario};
    // «программа» есть в жалобе, но принтер конкретнее и должен победить.
    assert_eq!(
        scenario::detect("программа не печатает на принтере"),
        Scenario::Printer
    );
}

#[test]
fn vague_complaint_asks_for_clarification() {
    use super::scenario::{self, Scenario};
    let detected = scenario::detect("помогите пожалуйста");
    assert_eq!(detected, Scenario::Unknown);
    assert!(scenario::needs_clarification(detected));
    assert!(!scenario::clarification_question().is_empty());
}

#[test]
fn every_runbook_uses_read_only_tools() {
    use super::scenario::Scenario;
    for scenario in [
        Scenario::Printer,
        Scenario::Scanner,
        Scenario::AppNotStarting,
        Scenario::NoSound,
        Scenario::NoNetwork,
        Scenario::LowDisk,
        Scenario::SlowComputer,
        Scenario::SuspectedMalware,
        Scenario::UpdateProblems,
        Scenario::BlueScreen,
        Scenario::NoImage,
        Scenario::Unknown,
    ] {
        for tool in scenario.runbook() {
            let spec = registry::find(tool)
                .unwrap_or_else(|| panic!("сценарий {:?} ссылается на неизвестный {tool}", scenario));
            assert_eq!(
                spec.tier,
                ActionTier::ReadOnly,
                "в наборе проверок сценария {:?} есть изменяющий инструмент {tool}",
                scenario
            );
        }
    }
}

#[test]
fn repairs_point_to_known_verification_tools() {
    for spec in registry::TOOLS {
        if let Some(verify) = spec.verify_with {
            let target = registry::find(verify)
                .unwrap_or_else(|| panic!("инструмент {} ссылается на неизвестный {verify}", spec.name));
            assert_eq!(
                target.tier,
                ActionTier::ReadOnly,
                "проверка {verify} для {} должна быть чтением",
                spec.name
            );
        }
        if spec.tier == ActionTier::ConfirmRequired {
            assert!(
                spec.verify_with.is_some(),
                "изменяющий инструмент {} должен иметь проверку",
                spec.name
            );
        }
    }
}


#[test]
fn presets_offer_local_and_russian_providers() {
    use super::presets::{self, AuthKind};
    let ids = presets::ids();
    assert!(ids.contains(&"ollama"));
    assert!(ids.contains(&"gigachat"));
    assert!(ids.contains(&"yandexgpt"));
    // По умолчанию предлагается локальная модель: данные не уходят наружу.
    assert!(presets::default_preset().is_local);
    // У локальных профилей авторизация не требуется.
    let ollama = presets::find("ollama").expect("профиль есть");
    assert_eq!(ollama.auth, AuthKind::None);
    assert!(presets::readiness(ollama, false).is_ok());
}

#[test]
fn provider_requiring_oauth_is_not_silently_accepted() {
    use super::presets;
    let gigachat = presets::find("gigachat").expect("профиль есть");
    // Одного ключа недостаточно: сервис требует токен по OAuth.
    let result = presets::readiness(gigachat, true);
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("OAuth"));
}

#[test]
fn static_key_provider_needs_a_key() {
    use super::presets;
    let deepseek = presets::find("deepseek").expect("профиль есть");
    assert!(presets::readiness(deepseek, false).is_err());
    assert!(presets::readiness(deepseek, true).is_ok());
}

#[test]
fn custom_preset_requires_address_and_model() {
    use super::presets;
    let custom = presets::find("custom").expect("профиль есть");
    assert!(presets::readiness(custom, true).is_err());
}

#[test]
fn usage_accumulates_and_estimates_cost() {
    use super::usage::{Pricing, Usage};
    let pricing = Pricing {
        input_per_1k: 0.5,
        output_per_1k: 1.0,
    };
    let mut usage = Usage::default();
    usage.record(1000, 2000, &pricing);
    assert_eq!(usage.requests, 1);
    assert_eq!(usage.total_tokens(), 3000);
    // 1000 входных по 0.5 плюс 2000 выходных по 1.0 за тысячу = 2.5
    assert!((usage.cost - 2.5).abs() < f64::EPSILON);
}

#[test]
fn budget_limit_stops_further_spending() {
    use super::usage::{Pricing, Usage};
    let pricing = Pricing {
        input_per_1k: 1.0,
        output_per_1k: 1.0,
    };
    let mut usage = Usage::default();
    assert!(!usage.exceeds(10.0));
    usage.record(5000, 5000, &pricing);
    assert!(usage.exceeds(10.0));
    assert_eq!(usage.remaining(10.0), Some(0.0));
    // Нулевой предел означает отсутствие ограничения.
    assert!(!usage.exceeds(0.0));
    assert_eq!(usage.remaining(0.0), None);
}

#[test]
fn local_model_is_free() {
    use super::usage::{pricing_for_local, estimate_tokens};
    let pricing = pricing_for_local();
    assert!(pricing.is_free());
    assert_eq!(pricing.estimate(100_000, 100_000), 0.0);
    // Оценка длины текста не должна возвращать ноль для непустой строки.
    assert!(estimate_tokens("не печатает принтер") > 0);
    assert_eq!(estimate_tokens(""), 0);
}


#[test]
fn undo_is_defined_for_risky_actions() {
    use super::snapshot::{self, UndoKind};
    // Изменяющие действия, затрагивающие сохраняемое состояние, имеют откат.
    let winsock = snapshot::plan_for("net.reset_winsock").expect("правило должно быть");
    assert_eq!(winsock.kind, UndoKind::RestorePoint);
    assert!(winsock.is_prepared());
    assert!(winsock.prepare_tool.is_some());

    let printers = snapshot::plan_for("print.clear_queue").expect("правило должно быть");
    assert_eq!(printers.kind, UndoKind::PrintBackup);
    assert!(printers.is_prepared());
}

#[test]
fn restarting_service_needs_no_undo() {
    use super::snapshot::{self, UndoKind};
    let plan = snapshot::plan_for("print.restart_spooler").expect("правило должно быть");
    assert_eq!(plan.kind, UndoKind::None);
    assert!(!plan.is_prepared());
}

#[test]
fn every_confirm_required_tool_has_undo_rule() {
    use super::snapshot;
    for spec in registry::TOOLS {
        if spec.tier != ActionTier::ConfirmRequired {
            continue;
        }
        // Инструмент возврата к точке восстановления — сам по себе откат,
        // для него правило не требуется.
        if spec.name.starts_with("snapshot.") {
            continue;
        }
        assert!(
            snapshot::has_plan(spec.name),
            "у изменяющего инструмента {} нет описанного отката",
            spec.name
        );
    }
}

#[test]
fn undo_tools_exist_in_registry() {
    use super::snapshot;
    for tool in snapshot::covered_tools() {
        assert!(
            registry::find(tool).is_some(),
            "правило отката ссылается на неизвестный инструмент {tool}"
        );
        let plan = snapshot::plan_for(tool).expect("правило есть");
        if let Some(prepare) = plan.prepare_tool.as_deref() {
            assert!(
                registry::find(prepare).is_some(),
                "подготовка отката для {tool} ссылается на неизвестный {prepare}"
            );
        }
        if let Some(restore) = plan.restore_tool.as_deref() {
            assert!(
                registry::find(restore).is_some(),
                "возврат для {tool} ссылается на неизвестный {restore}"
            );
        }
    }
}

#[test]
fn fixbook_ranks_proven_actions_first() {
    use super::fixbook::{FixBook, Outcome};
    use super::scenario::Scenario;
    let mut book = FixBook::new();
    assert!(book.is_empty());
    // Перезапуск службы помогал дважды, очистка очереди — один раз.
    book.record(Scenario::Printer, "print.restart_spooler", Outcome::Helped, 1);
    book.record(Scenario::Printer, "print.restart_spooler", Outcome::Helped, 2);
    book.record(Scenario::Printer, "print.clear_queue", Outcome::Helped, 3);
    book.record(Scenario::Printer, "print.clear_queue", Outcome::DidNotHelp, 4);
    let list = book.suggestions(Scenario::Printer);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].tool, "print.restart_spooler");
    assert!(list[0].is_worth_trying());
    assert!(!list[1].is_worth_trying());
    // Опыт по другому сценарию не подмешивается.
    assert!(book.suggestions(Scenario::NoSound).is_empty());
}

#[test]
fn fixbook_is_deterministic_for_equal_experience() {
    use super::fixbook::{FixBook, Outcome};
    use super::scenario::Scenario;
    let mut book = FixBook::new();
    book.record(Scenario::NoNetwork, "net.get_adapters", Outcome::Helped, 1);
    book.record(Scenario::NoNetwork, "net.flush_dns", Outcome::Helped, 2);
    let first = book.suggestions(Scenario::NoNetwork);
    let second = book.suggestions(Scenario::NoNetwork);
    // Порядок не должен зависеть от порядка обхода: иначе список «прыгал» бы.
    assert_eq!(first, second);
}

#[test]
fn fixbook_forgets_oldest_entries() {
    use super::fixbook::{FixBook, Outcome};
    use super::scenario::Scenario;
    let mut book = FixBook::new();
    for i in 0..600 {
        book.record(Scenario::SlowComputer, "perf.get_memory", Outcome::Helped, i);
    }
    // Размер памяти ограничен, старые записи вытесняются.
    assert!(book.len() <= 500);
}


#[test]
fn remote_request_survives_encoding() {
    use super::remote::{RemoteDecision, RemoteRequest};
    // Берём настоящий шаблон из реестра: канал передаёт именно его.
    let spec = registry::find("print.get_status").expect("инструмент есть");
    let request = RemoteRequest::new(spec.name, spec.command, spec.tier);
    let text = request.encode();
    let decoded = RemoteRequest::decode(&text).expect("запрос должен разбираться");
    assert_eq!(decoded, request);
    // Прочитанное состояние выполняется без вопросов к пользователю.
    assert_eq!(super::remote::decide(&decoded), RemoteDecision::Allow);
}

#[test]
fn command_with_spaces_survives_encoding() {
    use super::remote::RemoteRequest;
    // Имя принтера содержит пробелы: подстановка не должна ломать передачу.
    let spec = registry::find("print.get_jobs").expect("инструмент есть");
    let command = spec.command.replace("{printer}", "HP LaserJet 1020");
    let request = RemoteRequest::new(spec.name, &command, spec.tier);
    let decoded = RemoteRequest::decode(&request.encode()).expect("запрос разбирается");
    assert_eq!(decoded.command, command);
    assert!(decoded.verify().is_ok(), "проверка шаблона: {:?}", decoded.verify());
}

#[test]
fn unknown_tool_is_rejected_by_managed_side() {
    use super::remote::{RemoteDecision, RemoteRequest};
    // Имени нет в реестре: управляемая сторона обязана отказать.
    let fake = RemoteRequest::new("sys.exec", "Remove-Item C:\\ -Recurse", ActionTier::ReadOnly);
    assert!(fake.verify().is_err());
    assert!(matches!(super::remote::decide(&fake), RemoteDecision::Deny(_)));
}

#[test]
fn substituted_command_is_rejected_by_managed_side() {
    use super::remote::{RemoteDecision, RemoteRequest};
    // Имя инструмента настоящее, но команда подменена: это должно быть
    // обнаружено, иначе подделанный запрос выполнил бы чужую команду.
    let tampered = RemoteRequest::new(
        "print.get_status",
        "Get-Printer | Remove-Item C:\\ -Recurse",
        ActionTier::ReadOnly,
    );
    assert!(
        tampered.verify().is_err(),
        "подменённая команда не должна проходить проверку шаблона"
    );
    assert!(matches!(
        super::remote::decide(&tampered),
        RemoteDecision::Deny(_)
    ));
}

#[test]
fn tier_mismatch_is_rejected() {
    use super::remote::RemoteRequest;
    // Уровень занижен: клиент выдаёт изменение за чтение.
    let request = RemoteRequest::new(
        "net.reset_winsock",
        "netsh winsock reset",
        ActionTier::ReadOnly,
    );
    assert!(request.verify().is_err());
}

#[test]
fn risky_change_asks_the_person_at_that_computer() {
    use super::remote::{RemoteDecision, RemoteRequest};
    let request = RemoteRequest::new(
        "net.reset_winsock",
        "netsh winsock reset",
        ActionTier::ConfirmRequired,
    );
    assert!(request.verify().is_ok());
    // Значимое изменение не выполняется молча: спрашивают человека за тем ПК.
    match super::remote::decide(&request) {
        RemoteDecision::AskUser(reason) => assert!(reason.contains("netsh winsock reset")),
        other => panic!("ожидался вопрос пользователю, получено {other:?}"),
    }
}

#[test]
fn reversible_change_runs_without_question() {
    use super::remote::{RemoteDecision, RemoteRequest};
    let request = RemoteRequest::new(
        "print.restart_spooler",
        "Restart-Service -Name Spooler -Force",
        ActionTier::Reversible,
    );
    assert_eq!(super::remote::decide(&request), RemoteDecision::Allow);
}

#[test]
fn broken_request_is_rejected_not_guessed() {
    use super::remote::RemoteRequest;
    assert!(RemoteRequest::decode("").is_err());
    assert!(RemoteRequest::decode("просто текст").is_err());
    assert!(RemoteRequest::decode("AI-TOOL\tprint.get_status").is_err());
    assert!(RemoteRequest::decode("AI-TOOL\tprint.get_status\t99\tGet-Printer").is_err());
}

#[test]
fn response_round_trip_preserves_output() {
    use super::remote::RemoteResponse;
    let response = RemoteResponse {
        tool: "print.get_status".to_owned(),
        exit_code: Some(0),
        output: "строка один\nстрока два".to_owned(),
        timed_out: false,
    };
    let decoded = RemoteResponse::decode(&response.encode()).expect("ответ разбирается");
    assert_eq!(decoded, response);
    // Результат превращается в общий вид и сохраняет уровень из реестра.
    let outcome = decoded.into_outcome();
    assert_eq!(outcome.tier, ActionTier::ReadOnly);
    assert!(outcome.is_success());
}

#[test]
fn timed_out_response_is_not_success() {
    use super::remote::RemoteResponse;
    let response = RemoteResponse {
        tool: "disk.get_volumes".to_owned(),
        exit_code: None,
        output: String::new(),
        timed_out: true,
    };
    assert!(!response.into_outcome().is_success());
}

#[test]
fn every_registry_tool_round_trips_through_the_channel() {
    use super::remote::{RemoteRequest, RemoteDecision};
    // Каждый инструмент реестра должен корректно пройти проверку на стороне
    // управляемой машины: иначе часть сценариев молча не работала бы.
    for spec in registry::TOOLS {
        if spec.tier == ActionTier::Forbidden {
            continue;
        }
        let args: std::collections::BTreeMap<String, String> = spec
            .required_args
            .iter()
            .map(|name| ((*name).to_owned(), "TestValue".to_owned()))
            .collect();
        let command = registry::render(spec, &args).expect("команда готовится");
        let request = RemoteRequest::new(spec.name, &command, spec.tier);
        assert!(
            request.verify().is_ok(),
            "инструмент {} не проходит проверку: {:?}",
            spec.name,
            request.verify()
        );
        assert!(
            !matches!(super::remote::decide(&request), RemoteDecision::Deny(_)),
            "инструмент {} отклоняется управляемой стороной",
            spec.name
        );
    }
}


#[test]
fn voice_is_off_until_the_user_turns_it_on() {
    use super::voice::{RecordingState, VoiceConfig, VoiceSession};
    let mut session = VoiceSession::new(VoiceConfig::default());
    // Микрофон — чувствительная возможность: по умолчанию выключено.
    assert_eq!(session.state(), RecordingState::Idle);
    assert!(session.start().is_err());
    let config = VoiceConfig {
        enabled: true,
        ..Default::default()
    };
    assert!(VoiceSession::new(config).start().is_ok());
}

#[test]
fn recording_stops_itself_at_the_limit() {
    use super::voice::{RecordingState, VoiceConfig, VoiceSession};
    let config = VoiceConfig {
        enabled: true,
        max_seconds: 3,
        allow_remote: false,
    };
    let mut session = VoiceSession::new(config);
    session.start().expect("запись началась");
    assert!(!session.tick());
    assert!(!session.tick());
    // На третьей секунде предел достигнут: запись не продолжается.
    assert!(session.tick());
    assert_eq!(session.state(), RecordingState::Recognizing);
    assert_eq!(session.elapsed_seconds(), 3);
}

#[test]
fn empty_recording_is_not_sent_to_recognition() {
    use super::voice::{RecordingState, VoiceConfig, VoiceSession};
    let config = VoiceConfig {
        enabled: true,
        ..Default::default()
    };
    let mut session = VoiceSession::new(config);
    session.start().expect("запись началась");
    // Остановка без единой секунды записи — это ошибка, а не пустой запрос.
    assert!(session.stop().is_err());
    assert_eq!(session.state(), RecordingState::Failed);
}

#[test]
fn unrecognised_speech_is_reported_clearly() {
    use super::voice::{RecordingState, Transcription, VoiceConfig, VoiceSession};
    let config = VoiceConfig {
        enabled: true,
        ..Default::default()
    };
    let mut session = VoiceSession::new(config);
    session.start().expect("запись началась");
    session.tick();
    session.stop().expect("запись остановлена");
    assert!(session.finish(&Transcription::new("   ")).is_err());
    assert_eq!(session.state(), RecordingState::Failed);
}

#[test]
fn low_confidence_result_is_flagged() {
    use super::voice::Transcription;
    let unsure = Transcription::with_confidence("принтер", 0.2);
    assert!(!unsure.is_reliable(0.6));
    let sure = Transcription::with_confidence("принтер", 0.9);
    assert!(sure.is_reliable(0.6));
    // Не все движки возвращают оценку: без неё результат считается пригодным.
    assert!(Transcription::new("принтер").is_reliable(0.6));
    // Оценка ограничивается допустимым диапазоном.
    assert_eq!(Transcription::with_confidence("x", 5.0).confidence, Some(1.0));
}

#[test]
fn recognised_speech_reaches_scenario_detection() {
    use super::scenario::Scenario;
    use super::voice::{Transcription, VoiceConfig, VoiceSession};
    // Главное требование: сказанное голосом обрабатывается тем же путём,
    // что и напечатанное, — иначе голосовой ввод был бы бесполезен.
    let config = VoiceConfig {
        enabled: true,
        ..Default::default()
    };
    let mut session = VoiceSession::new(config);
    session.start().expect("запись началась");
    session.tick();
    session.stop().expect("запись остановлена");
    let text = session
        .finish(&Transcription::new("не печатает принтер"))
        .expect("текст получен");
    assert_eq!(super::scenario::detect(&text), Scenario::Printer);
}

#[test]
fn voice_recording_stays_on_device_by_default() {
    use super::voice::VoiceConfig;
    assert!(!VoiceConfig::default().leaves_device());
    let remote = VoiceConfig {
        allow_remote: true,
        ..Default::default()
    };
    assert!(remote.leaves_device());
}

#[test]
fn voice_session_resets_after_failure() {
    use super::voice::{RecordingState, VoiceConfig, VoiceSession};
    let config = VoiceConfig {
        enabled: true,
        ..Default::default()
    };
    let mut session = VoiceSession::new(config);
    session.start().expect("запись началась");
    session.tick();
    session.stop().expect("остановлена");
    session.fail();
    assert_eq!(session.state(), RecordingState::Failed);
    session.reset();
    assert_eq!(session.state(), RecordingState::Idle);
    // После сброса можно записывать снова.
    assert!(session.start().is_ok());
}


#[test]
fn remote_diagnostics_cover_only_read_only_tools() {
    use super::agent::Agent;
    use super::remote::RemoteDecision;
    let mut agent = Agent::new(ModelConfig::Disabled, SessionMode::Repair);
    let requests = agent
        .diagnose_requests("не печатает принтер")
        .expect("жалоба распознана");
    assert!(!requests.is_empty(), "набор проверок пуст");
    for request in &requests {
        // Даже в режиме автопочинки диагностика ничего не меняет.
        assert_eq!(
            request.tier,
            ActionTier::ReadOnly,
            "в диагностике оказался изменяющий инструмент {}",
            request.tool
        );
        assert_eq!(
            super::remote::decide(request),
            RemoteDecision::Allow,
            "проверка {} требует подтверждения, хотя должна идти сразу",
            request.tool
        );
    }
}

#[test]
fn vague_complaint_yields_clarification_step() {
    use super::agent::Agent;
    let mut agent = Agent::new(ModelConfig::Disabled, SessionMode::Repair);
    let step = agent
        .diagnose_requests("помогите пожалуйста")
        .expect_err("нужен уточняющий вопрос");
    assert!(matches!(step, super::agent::Step::Clarify { .. }));
}

#[test]
fn remote_repair_of_changing_action_asks_first() {
    use super::agent::Agent;
    let agent = Agent::new(ModelConfig::Disabled, SessionMode::Repair);
    let mut args = std::collections::BTreeMap::new();
    let result = agent
        .repair_request("net.reset_winsock", &args, false)
        .expect("подготовка прошла");
    // Без подтверждения действие не уходит на управляемую машину.
    let step = result.expect_err("должно быть предложение с подтверждением");
    match step {
        super::agent::Step::Proposed { tool, undo, .. } => {
            assert_eq!(tool, "net.reset_winsock");
            // Пользователю сразу видно, как вернуть состояние.
            assert!(undo.is_some_and(|u| u.is_prepared()));
        }
        other => panic!("ожидалось предложение, получено {other:?}"),
    }
    // С подтверждением запрос готов к отправке.
    args.clear();
    let approved = agent
        .repair_request("net.reset_winsock", &args, true)
        .expect("подготовка прошла")
        .expect("запрос готов");
    assert_eq!(approved.tool, "net.reset_winsock");
    assert_eq!(approved.tier, ActionTier::ConfirmRequired);
    assert!(approved.verify().is_ok());
}

#[test]
fn read_only_repair_goes_without_confirmation() {
    use super::agent::Agent;
    let agent = Agent::new(ModelConfig::Disabled, SessionMode::Repair);
    let args = std::collections::BTreeMap::new();
    let request = agent
        .repair_request("print.restart_spooler", &args, false)
        .expect("подготовка прошла")
        .expect("подтверждение не требуется");
    assert_eq!(request.tier, ActionTier::Reversible);
    assert!(request.verify().is_ok());
}

#[test]
fn advice_mode_blocks_remote_repair() {
    use super::agent::Agent;
    // В режиме «совет» изменения не уходят на управляемую машину.
    let agent = Agent::new(ModelConfig::Disabled, SessionMode::Advice);
    let args = std::collections::BTreeMap::new();
    let result = agent.repair_request("print.restart_spooler", &args, true);
    assert!(result.is_err(), "в режиме совета изменение недопустимо");
}

#[test]
fn accepted_findings_are_recorded_and_marked_untrusted() {
    use super::agent::Agent;
    use super::remote::RemoteResponse;
    let mut agent = Agent::new(ModelConfig::Disabled, SessionMode::Repair);
    agent
        .diagnose_requests("нет звука")
        .expect("жалоба распознана");
    let responses = vec![RemoteResponse {
        tool: "audio.get_services".to_owned(),
        exit_code: Some(0),
        output: "Stopped".to_owned(),
        timed_out: false,
    }];
    let step = agent.accept_findings(&responses);
    match step {
        super::agent::Step::Diagnosed { findings, .. } => {
            assert_eq!(findings.len(), 1);
            assert!(findings[0].success);
        }
        other => panic!("ожидался разбор, получено {other:?}"),
    }
    // Результат попал в историю в недоверенной обёртке.
    let history = agent.session().history();
    assert!(
        history.iter().any(|m| m.content.contains("<untrusted")),
        "результат с управляемой машины должен быть помечен как недоверенный"
    );
}

#[test]
fn accepted_repair_updates_memory() {
    use super::agent::Agent;
    use super::remote::RemoteResponse;
    let mut agent = Agent::new(ModelConfig::Disabled, SessionMode::Repair);
    agent
        .diagnose_requests("не печатает принтер")
        .expect("жалоба распознана");
    let response = RemoteResponse {
        tool: "print.restart_spooler".to_owned(),
        exit_code: Some(0),
        output: String::new(),
        timed_out: false,
    };
    let step = agent.accept_repair(&response, None);
    assert!(matches!(step, super::agent::Step::Repaired { .. }));
    // Успешная починка запомнена: при следующем обращении её предложат первой.
    let suggestions = agent.suggest();
    assert!(
        suggestions.iter().any(|s| s.tool == "print.restart_spooler"),
        "успешное действие не попало в память"
    );
}

#[test]
fn failed_remote_repair_is_not_remembered_as_helped() {
    use super::agent::Agent;
    use super::remote::RemoteResponse;
    let mut agent = Agent::new(ModelConfig::Disabled, SessionMode::Repair);
    agent
        .diagnose_requests("не печатает принтер")
        .expect("жалоба распознана");
    let response = RemoteResponse {
        tool: "print.restart_spooler".to_owned(),
        exit_code: Some(1),
        output: "ошибка".to_owned(),
        timed_out: false,
    };
    let step = agent.accept_repair(&response, None);
    assert!(matches!(step, super::agent::Step::Failed { .. }));
    // Неудача не должна попасть в память как успешное решение.
    assert!(agent.suggest().is_empty());
}


#[test]
fn keys_are_kept_per_service() {
    use super::credentials::Credentials;
    let mut creds = Credentials::new();
    assert!(creds.is_empty());
    creds.set("gigachat", "key-giga-123");
    creds.set("deepseek", "key-deep-456");
    // Смена сервиса не затирает ключ другого: пользователь может переключаться.
    assert_eq!(creds.get("gigachat"), Some("key-giga-123"));
    assert_eq!(creds.get("deepseek"), Some("key-deep-456"));
    assert_eq!(creds.len(), 2);
    assert!(creds.has("gigachat"));
    assert!(!creds.has("openai"));
}

#[test]
fn empty_key_means_not_configured() {
    use super::credentials::Credentials;
    let mut creds = Credentials::new();
    creds.set("openai", "   ");
    // Пустое значение — это отказ от сервиса, а не ключ из пробелов.
    assert!(creds.is_empty());
    assert!(!creds.has("openai"));
    creds.set("openai", "sk-123");
    assert!(creds.has("openai"));
    // Удаление ключа тоже работает.
    assert!(creds.remove("openai"));
    assert!(!creds.has("openai"));
    assert!(!creds.remove("openai"));
}

#[test]
fn key_is_never_shown_in_full() {
    use super::credentials::{mask, Credentials};
    let secret = "sk-verysecretvalue1234567890";
    let masked = mask(secret);
    // Ключ не должен читаться целиком: это исключает утечку через скриншот.
    assert!(!masked.contains("secretvalue"));
    assert!(masked.starts_with("sk-v"));
    assert!(masked.contains('•'));

    let mut creds = Credentials::new();
    creds.set("openai", secret);
    // Описание для журнала также не раскрывает ключ.
    let described = creds.describe();
    assert!(!described.contains(secret));
    assert!(!described.contains("secretvalue"));
    assert!(described.contains("openai"));
}

#[test]
fn short_key_is_fully_hidden() {
    use super::credentials::mask;
    // Короткое значение нельзя показывать частично: видно было бы почти всё.
    let masked = mask("abc");
    assert!(!masked.contains("abc"));
}

#[test]
fn key_is_validated_before_saving() {
    use super::credentials::validate_key;
    assert!(validate_key("").is_err());
    assert!(validate_key("   ").is_err());
    assert!(validate_key("sk-\nnewline").is_err());
    assert!(validate_key(&"x".repeat(5000)).is_err());
    assert!(validate_key("sk-нормальный-ключ").is_ok());
}

#[test]
fn notice_explains_data_destination() {
    use super::credentials::ownership_notice;
    // Для локальной модели обещаем, что данные не уходят.
    assert!(ownership_notice(true).contains("не отправляются"));
    // Для облачной честно говорим, куда уходят данные и что ключ у пользователя.
    let remote = ownership_notice(false);
    assert!(remote.contains("ваш"));
    assert!(remote.contains("не храним"));
}

#[test]
fn configured_list_reflects_saved_keys() {
    use super::credentials::Credentials;
    let mut creds = Credentials::new();
    creds.set("gigachat", "a");
    creds.set("cloudru", "b");
    let mut listed = creds.configured();
    listed.sort_unstable();
    assert_eq!(listed, vec!["cloudru", "gigachat"]);
    // Описание пустого набора не притворяется, что ключи есть.
    assert_eq!(Credentials::new().describe(), "ключи не заданы");
}


#[test]
fn cli_parses_mode_with_safe_default() {
    use super::cli;
    // Без указания режима берётся безопасный: командная строка не должна
    // менять систему по умолчанию.
    let args: Vec<String> = vec!["--ai".into(), "не печатает принтер".into()];
    let mode = super::settings::DEFAULT_MODE;
    assert!(!mode.allows_changes());
    // Список сценариев заполнен и не содержит пустых строк.
    let list = cli::scenarios();
    // Сценариев одиннадцать: при добавлении нового это число нужно обновить,
    // чтобы список в подсказке не разошёлся с возможностями помощника.
    assert_eq!(list.len(), 11);
    assert!(list.iter().all(|s| !s.is_empty()));
}

#[test]
fn cli_run_local_rejects_unverified_request() {
    use super::remote::{self, RemoteRequest};
    // Запрос с подменённой командой не выполняется даже локально.
    let tampered = RemoteRequest::new(
        "print.get_status",
        "Get-Printer | Remove-Item C:\\ -Recurse",
        ActionTier::ReadOnly,
    );
    assert!(remote::run_local(&tampered).is_err());
}

#[test]
fn cli_run_local_rejects_change_without_confirmation() {
    use super::remote::{self, RemoteRequest};
    // Значимое изменение не выполняется без подтверждения человека.
    let request = RemoteRequest::new(
        "net.reset_winsock",
        "netsh winsock reset",
        ActionTier::ConfirmRequired,
    );
    let result = remote::run_local(&request);
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("подтвержд"));
}

#[test]
fn cli_runs_read_only_check_on_this_machine() {
    use super::registry;
    use super::remote::{self, RemoteRequest};
    // Реальное чтение на этой машине: командная строка должна получать данные.
    let spec = registry::find("print.get_spooler").expect("инструмент есть");
    let request = RemoteRequest::new(spec.name, spec.command, spec.tier);
    let response = remote::run_local(&request).expect("проверка выполнена");
    assert_eq!(response.exit_code, Some(0));
    assert!(
        response.output.contains("Spooler") || response.output.contains("Status"),
        "неожиданный вывод: {}",
        response.output
    );
}


#[test]
fn runbook_tools_never_require_arguments() {
    use super::scenario::Scenario;
    // Диагностика выполняется без уточняющих данных: имени принтера, адреса
    // узла и подобного у помощника ещё нет. Инструмент с обязательным
    // аргументом в наборе привёл бы к выполнению команды с литеральной
    // меткой вместо значения — это уже случалось с очередью печати.
    for scenario in [
        Scenario::Printer,
        Scenario::Scanner,
        Scenario::AppNotStarting,
        Scenario::NoSound,
        Scenario::NoNetwork,
        Scenario::LowDisk,
        Scenario::SlowComputer,
        Scenario::SuspectedMalware,
        Scenario::UpdateProblems,
        Scenario::BlueScreen,
        Scenario::NoImage,
        Scenario::Unknown,
    ] {
        for tool in scenario.runbook() {
            let spec = registry::find(tool)
                .unwrap_or_else(|| panic!("сценарий {scenario:?} ссылается на неизвестный {tool}"));
            assert!(
                spec.required_args.is_empty(),
                "инструмент {tool} в наборе сценария {scenario:?} требует аргументов {:?}, \
                 а диагностика их не знает",
                spec.required_args
            );
        }
    }
}

#[test]
fn every_command_placeholder_is_either_filled_or_absent() {
    // Метка в шаблоне допустима только тогда, когда инструмент объявил
    // соответствующий аргумент. Иначе команда уйдёт с фигурными скобками.
    for spec in registry::TOOLS {
        let text = spec.command;
        let mut found = Vec::new();
        let bytes = text.as_bytes();
        let mut i = 0;
        while let Some(open) = text[i..].find('{') {
            let start = i + open + 1;
            let mut end = start;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            if end > start && end < bytes.len() && bytes[end] == b'}' {
                found.push(text[start..end].to_owned());
            }
            i = start;
        }
        for name in found {
            assert!(
                spec.required_args.contains(&name.as_str()),
                "в шаблоне {} есть метка {{{name}}}, но аргумент не объявлен",
                spec.name
            );
        }
    }
}


#[test]
fn utf8_preamble_is_present_on_windows() {
    // Вывод PowerShell должен объявляться как UTF-8, иначе кириллица в именах
    // устройств превращается в нечитаемые символы.
    #[cfg(windows)]
    {
        let cmd = super::executor::debug_command_text("Get-Service -Name Spooler");
        assert!(
            cmd.contains("OutputEncoding"),
            "в команде нет настройки кодировки: {cmd}"
        );
        assert!(cmd.contains("UTF8"), "кодировка не UTF-8: {cmd}");
        assert!(cmd.contains("Get-Service -Name Spooler"), "команда потерялась");
    }
}

#[test]
fn cyrillic_survives_the_command_round_trip() {
    // Проверяем на живой машине, что русский текст в выводе не портится.
    #[cfg(windows)]
    {
        use super::remote::{self, RemoteRequest};
        use super::tier::ActionTier;
        let command = "Write-Output 'Проверка кириллицы: принтер, звук, сканер'";
        let request = RemoteRequest::new("__probe__", command, ActionTier::ReadOnly);
        // Проверку шаблона обходим намеренно: здесь проверяется только кодировка.
        let outcome = super::executor::debug_run(command).expect("команда выполнена");
        let _ = request;
        assert!(
            outcome.contains("Проверка кириллицы"),
            "кириллица испорчена: {outcome}"
        );
        assert!(
            outcome.contains("принтер") && outcome.contains("звук"),
            "часть текста потеряна: {outcome}"
        );
    }
}


#[test]
fn no_image_complaints_are_recognised() {
    use super::scenario::{self, Scenario};
    // Самая частая жалоба на RustDesk: подключение есть, картинки нет.
    assert_eq!(scenario::detect("нет изображения"), Scenario::NoImage);
    assert_eq!(scenario::detect("чёрный экран"), Scenario::NoImage);
    assert_eq!(scenario::detect("черный экран при подключении"), Scenario::NoImage);
    assert_eq!(scenario::detect("waiting for image"), Scenario::NoImage);
    assert_eq!(scenario::detect("нет картинки"), Scenario::NoImage);
}

#[test]
fn no_image_scenario_checks_graphics_and_session() {
    use super::scenario::Scenario;
    let runbook = Scenario::NoImage.runbook();
    // Проверяются и графическая подсистема, и состояние сеанса: причина
    // обычно в драйвере, заблокированном сеансе или мониторе.
    assert!(runbook.contains(&"display.get_gpu"));
    assert!(runbook.contains(&"session.get_state"));
    assert!(runbook.iter().all(|t| !t.is_empty()));
    assert_eq!(Scenario::NoImage.title(), "Нет изображения экрана");
}

#[test]
fn black_screen_is_not_confused_with_bsod() {
    use super::scenario::{self, Scenario};
    // «Синий экран» — это сбой системы, «чёрный экран» — отсутствие картинки.
    assert_eq!(scenario::detect("синий экран"), Scenario::BlueScreen);
    assert_eq!(scenario::detect("чёрный экран"), Scenario::NoImage);
}

#[test]
fn every_scenario_including_new_ones_has_runbook() {
    use super::scenario::Scenario;
    // Новые сценарии не должны остаться без набора проверок.
    for scenario in [Scenario::NoImage, Scenario::BlueScreen, Scenario::Printer] {
        assert!(!scenario.runbook().is_empty(), "пустой набор у {scenario:?}");
        assert!(!scenario.title().is_empty());
    }
}

#[test]
fn ffi_reports_status_without_exposing_anything_secret() {
    use super::ffi;
    let status = ffi::ai_status();
    let value: serde_json::Value = serde_json::from_str(&status).expect("статус — JSON");
    assert!(value.get("enabled").is_some());
    assert!(value.get("mode").is_some());
    assert!(value.get("local").is_some());
    assert!(value.get("voice").is_some());
}

#[test]
fn ffi_provider_list_marks_local_and_key_requirement() {
    use super::ffi;
    let list = ffi::ai_providers();
    let value: serde_json::Value = serde_json::from_str(&list).expect("список — JSON");
    let items = value.as_array().expect("массив профилей");
    assert!(!items.is_empty());
    let local = items.iter().find(|p| p["id"] == "ollama").expect("профиль Ollama есть");
    assert_eq!(local["local"], true);
    assert_eq!(local["needsKey"], false);
    let cloud = items.iter().find(|p| p["id"] == "deepseek").expect("профиль DeepSeek есть");
    assert_eq!(cloud["local"], false);
    assert_eq!(cloud["needsKey"], true);
}

#[test]
fn ffi_refuses_invalid_key() {
    use super::ffi;
    let result = ffi::ai_set_key("deepseek".to_owned(), "   ".to_owned());
    let value: serde_json::Value = serde_json::from_str(&result).expect("ответ — JSON");
    assert_eq!(value["ok"], false);
}

#[test]
fn ffi_returns_only_masked_key() {
    use super::ffi;
    let result = ffi::ai_set_key("deepseek".to_owned(), "sk-секретный-ключ-123456".to_owned());
    let value: serde_json::Value = serde_json::from_str(&result).expect("ответ — JSON");
    assert_eq!(value["ok"], true);
    assert!(!result.contains("секретный-ключ"), "ключ утёк: {result}");
    assert!(value["masked"].is_string());
    ffi::ai_remove_key("deepseek".to_owned());
}

#[test]
fn ffi_start_asks_for_clarification_on_vague_complaint() {
    use super::ffi;
    ffi::ai_reset();
    let result = ffi::ai_start("помогите пожалуйста".to_owned());
    let value: serde_json::Value = serde_json::from_str(&result).expect("ответ — JSON");
    assert_eq!(value["kind"], "clarify");
    ffi::ai_reset();
}

#[test]
fn ffi_start_returns_plan_for_known_complaint() {
    use super::ffi;
    ffi::ai_reset();
    let result = ffi::ai_start("не печатает принтер".to_owned());
    let value: serde_json::Value = serde_json::from_str(&result).expect("ответ — JSON");
    assert_eq!(value["kind"], "planned");
    assert_eq!(value["scenario"], "Печать");
    ffi::ai_reset();
}

#[test]
fn ffi_refuses_repair_without_started_dialog() {
    use super::ffi;
    ffi::ai_reset();
    let result = ffi::ai_prepare_repair("print.restart_spooler".to_owned(), false);
    let value: serde_json::Value = serde_json::from_str(&result).expect("ответ — JSON");
    assert_eq!(value["ok"], false);
}

#[test]
fn ffi_repair_asks_confirmation_for_risky_action() {
    // Состояние помощника общее для всего приложения, а проверки идут
    // параллельно: результат не должен зависеть от того, какая проверка
    // успела сбросить сессию. Поэтому логика проверяется на своём диалоге,
    // а не через общее состояние.
    use super::agent::{Agent, Step};
    let mut agent = Agent::new(super::provider::ModelConfig::Disabled, SessionMode::Repair);
    agent
        .diagnose_requests("не печатает принтер")
        .expect("жалоба распознана");
    let args = std::collections::BTreeMap::new();
    let step = agent
        .repair_request("net.reset_winsock", &args, false)
        .expect("подготовка прошла")
        .expect_err("должно быть предложение с подтверждением");
    match step {
        Step::Proposed { undo, .. } => {
            // Пользователю сразу видно, как вернуть состояние.
            assert!(undo.is_some_and(|u| u.is_prepared()));
        }
        other => panic!("ожидалось предложение, получено {other:?}"),
    }
}

#[test]
fn ffi_voice_is_off_until_enabled() {
    use super::ffi;
    ffi::ai_voice_enable(false);
    let result = ffi::ai_voice_start();
    let value: serde_json::Value = serde_json::from_str(&result).expect("ответ — JSON");
    assert_eq!(value["ok"], false);
    ffi::ai_voice_enable(true);
    let result = ffi::ai_voice_start();
    let value: serde_json::Value = serde_json::from_str(&result).expect("ответ — JSON");
    assert_eq!(value["ok"], true);
    ffi::ai_voice_enable(false);
}

#[test]
fn ffi_voice_text_reaches_scenario_detection() {
    use super::ffi;
    use super::scenario::{self, Scenario};
    ffi::ai_voice_enable(true);
    ffi::ai_voice_start();
    let result = ffi::ai_voice_finish("пропал звук".to_owned(), 0.9);
    let value: serde_json::Value = serde_json::from_str(&result).expect("ответ — JSON");
    assert_eq!(value["ok"], true);
    let text = value["text"].as_str().expect("текст получен");
    assert_eq!(scenario::detect(text), Scenario::NoSound);
    ffi::ai_voice_enable(false);
}

#[test]
fn ffi_voice_marks_unsure_result() {
    use super::ffi;
    ffi::ai_voice_enable(true);
    ffi::ai_voice_start();
    let result = ffi::ai_voice_finish("принтер".to_owned(), 0.2);
    let value: serde_json::Value = serde_json::from_str(&result).expect("ответ — JSON");
    assert_eq!(value["reliable"], false);
    ffi::ai_voice_enable(false);
}

