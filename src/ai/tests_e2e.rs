//! Сквозная проверка: от жалобы пользователя до починки.
//!
//! Проверяет весь путь целиком, а не отдельные части: распознавание жалобы,
//! подготовку проверок для управляемой машины, решение её стороны, починку и
//! запоминание результата. Такой тест ловит рассогласование между модулями,
//! которое модульные проверки пропускают.
//!
//! Изменения системы здесь не выполняются: починка имитируется ответом
//! управляемой машины, чтобы тест можно было запускать на любой машине.

use super::agent::{Agent, Step};
use super::credentials::Credentials;
use super::presets;
use super::remote::{self, RemoteDecision, RemoteResponse};
use super::scenario::Scenario;
use super::session::SessionMode;
use super::settings::DEFAULT_MODE;
use super::provider::ModelConfig;

#[test]
fn full_path_from_complaint_to_repair() {
    // 1. Пользователь жалуется обычными словами.
    let mut agent = Agent::new(ModelConfig::Disabled, SessionMode::Repair);
    let requests = agent
        .diagnose_requests("принтер не печатает, помогите")
        .expect("жалоба распознана");
    assert_eq!(agent.scenario(), Scenario::Printer);

    // 2. Проверки уходят на управляемую машину; её сторона их принимает.
    for request in &requests {
        assert_eq!(remote::decide(request), RemoteDecision::Allow);
        let decoded =
            remote::RemoteRequest::decode(&request.encode()).expect("запрос разбирается");
        assert_eq!(&decoded, request);
        assert!(decoded.verify().is_ok());
    }

    // 3. Управляемая машина отвечает: служба печати остановлена.
    let responses: Vec<RemoteResponse> = requests
        .iter()
        .map(|r| RemoteResponse {
            tool: r.tool.clone(),
            exit_code: Some(0),
            output: if r.tool == "print.get_spooler" {
                "{\"Status\":\"Stopped\"}".to_owned()
            } else {
                "[]".to_owned()
            },
            timed_out: false,
        })
        .collect();
    let step = agent.accept_findings(&responses);
    match step {
        Step::Diagnosed { scenario, findings } => {
            assert_eq!(scenario, "Печать");
            assert_eq!(findings.len(), requests.len());
        }
        other => panic!("ожидался разбор, получено {other:?}"),
    }

    // 4. Помощник предлагает перезапустить службу: это обратимое действие.
    let args = std::collections::BTreeMap::new();
    let request = agent
        .repair_request("print.restart_spooler", &args, false)
        .expect("подготовка прошла")
        .expect("подтверждение не требуется");
    // Проверка на стороне управляемой машины проходит.
    assert!(request.verify().is_ok());
    assert_eq!(remote::decide(&request), RemoteDecision::Allow);

    // 5. Починка выполнена, управляемая машина вернула успех.
    let repair_response = RemoteResponse {
        tool: request.tool.clone(),
        exit_code: Some(0),
        output: String::new(),
        timed_out: false,
    };
    let step = agent.accept_repair(&repair_response, None);
    assert!(matches!(step, Step::Repaired { .. }));

    // 6. Опыт запомнен: при следующей такой жалобе действие предложат первым.
    let suggestions = agent.suggest();
    assert!(
        suggestions.iter().any(|s| s.tool == "print.restart_spooler"),
        "успешная починка не запомнена: {suggestions:?}"
    );
}

#[test]
fn repair_requiring_confirmation_does_not_run_silently() {
    // Сброс сети меняет систему: без подтверждения он не уходит на выполнение.
    let agent = Agent::new(ModelConfig::Disabled, SessionMode::Repair);
    let args = std::collections::BTreeMap::new();
    let step = agent
        .repair_request("net.reset_winsock", &args, false)
        .expect("подготовка прошла")
        .expect_err("должно быть предложение");
    match step {
        Step::Proposed { undo, command, .. } => {
            assert!(command.contains("netsh winsock reset"));
            // Пользователю сразу видно, как вернуть состояние.
            assert!(undo.is_some_and(|u| u.is_prepared()));
        }
        other => panic!("ожидалось предложение, получено {other:?}"),
    }
}

#[test]
fn advice_mode_never_changes_the_computer() {
    // В режиме «совет» ни одно изменение не проходит, даже с подтверждением.
    let agent = Agent::new(ModelConfig::Disabled, SessionMode::Advice);
    let args = std::collections::BTreeMap::new();
    for tool in ["print.restart_spooler", "net.reset_winsock", "print.clear_queue"] {
        assert!(
            agent.repair_request(tool, &args, true).is_err(),
            "в режиме совета действие {tool} не должно выполняться"
        );
    }
    // Чтение при этом доступно: помощник может объяснить, что не так.
    let mut agent = Agent::new(ModelConfig::Disabled, SessionMode::Advice);
    let requests = agent
        .diagnose_requests("нет звука")
        .expect("жалоба распознана");
    assert!(!requests.is_empty());
}

#[test]
fn local_model_needs_no_key_and_no_consent() {
    // Локальная модель — самый простой путь: ключ не нужен, согласие не нужно.
    let mut creds = Credentials::new();
    let ollama = presets::find("ollama").expect("профиль есть");
    assert!(presets::readiness(ollama, creds.has(ollama.id)).is_ok());
    // Ключ можно не вводить вовсе.
    assert!(creds.is_empty());
    creds.set(ollama.id, "");
    assert!(creds.is_empty());
}

#[test]
fn cloud_provider_path_through_user_key() {
    // Облачный сервис: пользователь сам вводит ключ, мы его не храним.
    let deepseek = presets::find("deepseek").expect("профиль есть");
    let mut creds = Credentials::new();
    // Пока ключа нет, сервис не готов.
    assert!(presets::readiness(deepseek, creds.has(deepseek.id)).is_err());
    creds.set(deepseek.id, "sk-пользовательский-ключ");
    assert!(presets::readiness(deepseek, creds.has(deepseek.id)).is_ok());
    // Ключ не раскрывается ни в описании, ни в подсказке интерфейсу.
    let described = creds.describe();
    assert!(!described.contains("пользовательский-ключ"));
}

#[test]
fn default_mode_is_safe() {
    // Значение по умолчанию не меняет компьютер — это осознанный выбор.
    assert_eq!(DEFAULT_MODE, SessionMode::Advice);
    assert!(!DEFAULT_MODE.allows_changes());
}
