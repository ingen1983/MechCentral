//! Запуск помощника из командной строки.
//!
//! Нужен для двух вещей: чтобы проверить сценарий вживую без графического
//! интерфейса и чтобы администратор мог прогнать диагностику на машине
//! пользователя, не открывая окно.
//!
//! По умолчанию выполняется только чтение. Изменения требуют явного
//! подтверждения флагом: случайный запуск не должен ничего менять.

use super::agent::{Agent, Step};
use super::remote::{self, RemoteResponse};
use super::scenario;
use super::session::SessionMode;
use super::settings;
use hbb_common::log;
use std::collections::BTreeMap;

/// Разбирает аргументы и выполняет запрошенное действие.
///
/// Аргументы:
/// - `--ai <жалоба>` — распознать жалобу и показать план проверок;
/// - `--ai-run <жалоба>` — выполнить проверки на этой машине;
/// - `--ai-repair <инструмент>` — выполнить изменение (только с `--yes`);
/// - `--ai-list` — показать доступные инструменты;
/// - `--ai-mode advice|repair` — задать режим;
/// - `--yes` — подтвердить изменение.
pub fn run_from_args(args: &[String]) {
    let mode = parse_mode(args);
    let approved = args.iter().any(|a| a == "--yes");
    if args.iter().any(|a| a == "--ai-list") {
        print_tools(mode);
        return;
    }
    if let Some(tool) = value_after(args, "--ai-repair") {
        repair(tool, mode, approved);
        return;
    }
    if let Some(complaint) = value_after(args, "--ai-run") {
        run_diagnostics(complaint, mode);
        return;
    }
    if let Some(complaint) = value_after(args, "--ai") {
        plan_only(complaint, mode);
        return;
    }
    print_usage();
}

/// Разбирает режим работы; по умолчанию — безопасный.
fn parse_mode(args: &[String]) -> SessionMode {
    match value_after(args, "--ai-mode") {
        Some("repair") => SessionMode::Repair,
        Some("advice") | None => settings::DEFAULT_MODE,
        Some(other) => {
            println!("Неизвестный режим '{other}', используется безопасный.");
            settings::DEFAULT_MODE
        }
    }
}

/// Возвращает значение, следующее за указанным флагом.
fn value_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let index = args.iter().position(|a| a == flag)?;
    args.get(index + 1).map(String::as_str)
}

/// Показывает справку.
fn print_usage() {
    println!(
        "Помощник JTEK-Remote\n\
         \n\
         Использование:\n\
         \t--ai <жалоба>            распознать проблему и показать план проверок\n\
         \t--ai-run <жалоба>        выполнить безопасные проверки на этом компьютере\n\
         \t--ai-repair <инструмент> выполнить изменение (требуется --yes)\n\
         \t--ai-list                показать доступные инструменты\n\
         \t--ai-mode advice|repair  режим работы (по умолчанию advice)\n\
         \t--yes                    подтвердить изменение\n\
         \n\
         Примеры:\n\
         \t--ai \"не печатает принтер\"\n\
         \t--ai-run \"пропал звук\"\n\
         \t--ai-repair print.restart_spooler --yes"
    );
}

/// Показывает доступные инструменты для режима.
fn print_tools(mode: SessionMode) {
    println!("Режим: {:?}", mode);
    println!("{:-<60}", "");
    for spec in super::registry::TOOLS {
        if !mode.allows_changes() && spec.tier != super::tier::ActionTier::ReadOnly {
            continue;
        }
        println!("{:<32} {:?}", spec.name, spec.tier);
        println!("    {}", spec.summary);
    }
}

/// Распознаёт жалобу и показывает, что будет проверено.
fn plan_only(complaint: &str, mode: SessionMode) {
    let mut agent = Agent::new(settings::load_model_config(), mode);
    match agent.diagnose_requests(complaint) {
        Ok(requests) => {
            println!("Проблема: {}", agent.scenario().title());
            println!("Будут выполнены безопасные проверки:");
            for request in &requests {
                println!("  - {} ({:?})", request.tool, request.tier);
            }
            println!();
            println!("Чтобы выполнить их, запустите с ключом --ai-run.");
        }
        Err(Step::Clarify { question, .. }) => {
            println!("Не удалось определить проблему.");
            println!("{question}");
        }
        Err(other) => println!("Не удалось подготовить проверки: {other:?}"),
    }
}

/// Выполняет проверки на этом компьютере.
fn run_diagnostics(complaint: &str, mode: SessionMode) {
    let mut agent = Agent::new(settings::load_model_config(), mode);
    let requests = match agent.diagnose_requests(complaint) {
        Ok(requests) => requests,
        Err(Step::Clarify { question, .. }) => {
            println!("Не удалось определить проблему.");
            println!("{question}");
            return;
        }
        Err(other) => {
            println!("Не удалось подготовить проверки: {other:?}");
            return;
        }
    };
    println!("Проблема: {}", agent.scenario().title());
    println!("{:-<60}", "");
    let mut responses = Vec::with_capacity(requests.len());
    for request in &requests {
        // Управляемая сторона проверяет запрос так же, как при работе по сети.
        if let Err(reason) = request.verify() {
            println!("{:<28} пропущено: {reason}", request.tool);
            continue;
        }
        match remote::run_local(request) {
            Ok(response) => {
                let status = if response.exit_code == Some(0) {
                    "ок"
                } else {
                    "ошибка"
                };
                println!("{:<28} {}", request.tool, status);
                if !response.output.trim().is_empty() {
                    for line in response.output.lines().take(5) {
                        println!("    {line}");
                    }
                }
                responses.push(response);
            }
            Err(e) => println!("{:<28} не выполнено: {e}", request.tool),
        }
    }
    let step = agent.accept_findings(&responses);
    if let Step::Diagnosed { findings, .. } = step {
        let failed = findings.iter().filter(|f| !f.success).count();
        println!("{:-<60}", "");
        println!("Проверок выполнено: {}, с замечаниями: {failed}", findings.len());
    }
}

/// Выполняет изменение на этом компьютере.
fn repair(tool: &str, mode: SessionMode, approved: bool) {
    let mut agent = Agent::new(settings::load_model_config(), mode);
    let args = BTreeMap::new();
    let request = match agent.repair_request(tool, &args, approved) {
        Ok(Ok(request)) => request,
        Ok(Err(step)) => {
            // Подготовка вернула не запрос, а шаг с предложением: показываем
            // его пользователю и ничего не выполняем.
            match step {
                Step::Proposed {
                    tool,
                    command,
                    undo,
                    ..
                } => {
                    println!("Требуется подтверждение.");
                    println!("  инструмент: {tool}");
                    println!("  команда:    {command}");
                    if let Some(plan) = undo {
                        println!("  откат:      {}", plan.description);
                    }
                    println!();
                    println!("Повторите запуск с ключом --yes, если согласны.");
                }
                other => println!("Действие не выполнено: {other:?}"),
            }
            return;
        }
        Err(e) => {
            println!("Действие не разрешено: {e}");
            return;
        }
    };
    if let Err(reason) = request.verify() {
        println!("Проверка запроса не пройдена: {reason}");
        return;
    }
    match remote::run_local(&request) {
        Ok(response) => {
            let ok = response.exit_code == Some(0);
            println!(
                "{}: {}",
                tool,
                if ok { "выполнено" } else { "завершилось с ошибкой" }
            );
            if !response.output.trim().is_empty() {
                println!("{}", response.output);
            }
            let step = agent.accept_repair(&response, None);
            log::info!("AI assistant CLI repair: {:?}", step);
        }
        Err(e) => println!("Не выполнено: {e}"),
    }
}

/// Подсказка для автодополнения: список сценариев.
pub fn scenarios() -> Vec<&'static str> {
    [
        scenario::Scenario::Printer,
        scenario::Scenario::Scanner,
        scenario::Scenario::AppNotStarting,
        scenario::Scenario::NoSound,
        scenario::Scenario::NoNetwork,
        scenario::Scenario::LowDisk,
        scenario::Scenario::SlowComputer,
        scenario::Scenario::SuspectedMalware,
        scenario::Scenario::UpdateProblems,
        scenario::Scenario::BlueScreen,
        scenario::Scenario::NoImage,
    ]
    .iter()
    .map(|s| s.title())
    .collect()
}

/// Принимает ответ управляемой стороны так же, как при работе по сети.
pub fn response_from_local(request: &remote::RemoteRequest) -> Option<RemoteResponse> {
    remote::run_local(request).ok()
}
