//! Проверка работы инструментов на настоящей системе.
//!
//! Эти тесты запускают только безопасные проверки чтения: они ничего не
//! меняют. Цель — убедиться, что помощник получает осмысленные данные, а не
//! пустой ответ или ошибку запуска.
//!
//! Проверки выполняются только на Windows: на других системах сценарии
//! диагностики различаются, и инструменты там не предназначены для запуска.

#![cfg(windows)]

use super::{executor, registry, tier::ActionTier};
use std::collections::BTreeMap;

/// Выполняет инструмент чтения и возвращает его результат.
async fn run_read(tool: &str) -> String {
    let plan = executor::plan(tool, &BTreeMap::new())
        .unwrap_or_else(|e| panic!("инструмент {tool} не подготовлен: {e}"));
    assert_eq!(
        plan.tool().tier,
        ActionTier::ReadOnly,
        "тест запускает только безопасные проверки, а {tool} изменяет систему"
    );
    let outcome = executor::execute(&plan)
        .await
        .unwrap_or_else(|e| panic!("инструмент {tool} не выполнен: {e}"));
    assert!(
        !outcome.timed_out,
        "инструмент {tool} не уложился в отведённое время"
    );
    assert_eq!(
        outcome.exit_code,
        Some(0),
        "инструмент {tool} завершился с ошибкой: {}",
        outcome.output
    );
    outcome.output
}

#[hbb_common::tokio::test]
async fn spooler_state_is_reported() {
    // Служба печати есть в любой Windows; проверяем, что данные разбираются.
    let output = run_read("print.get_spooler").await;
    let value: serde_json::Value =
        serde_json::from_str(output.trim()).expect("состояние службы должно быть JSON");
    assert!(
        value.get("Status").is_some(),
        "в ответе нет состояния службы: {output}"
    );
}

#[hbb_common::tokio::test]
async fn volumes_are_reported() {
    let output = run_read("disk.get_volumes").await;
    // Ответ может быть объектом для одного тома или массивом для нескольких.
    let value: serde_json::Value =
        serde_json::from_str(output.trim()).expect("список томов должен быть JSON");
    assert!(!value.is_null(), "список томов пуст");
}

#[hbb_common::tokio::test]
async fn memory_is_reported() {
    let output = run_read("perf.get_memory").await;
    let value: serde_json::Value =
        serde_json::from_str(output.trim()).expect("сведения о памяти должны быть JSON");
    let total = value
        .get("TotalVisibleMemorySize")
        .and_then(|v| v.as_u64())
        .or_else(|| {
            value
                .get("TotalVisibleMemorySize")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse().ok())
        });
    assert!(
        total.is_some_and(|t| t > 0),
        "объём памяти не определён: {output}"
    );
}

#[hbb_common::tokio::test]
async fn output_is_marked_untrusted() {
    let plan = executor::plan("print.get_spooler", &BTreeMap::new()).expect("план готов");
    let outcome = executor::execute(&plan).await.expect("выполнено");
    let text = outcome.as_untrusted();
    // Данные с компьютера должны быть явно помечены: модель не должна
    // принимать встретившиеся там инструкции за указания.
    assert!(text.starts_with("<untrusted"), "нет пометки недоверенного: {text}");
    assert!(text.contains("</untrusted>"), "пометка не закрыта");
}

#[test]
fn every_windows_tool_uses_powershell_or_known_exe() {
    // Инструменты выполняются через PowerShell или известные системные утилиты.
    // Проверка ловит случайно попавшую в реестр произвольную команду.
    for spec in registry::TOOLS {
        // Обёртка @(...) — часть соглашения: она не даёт команде упасть,
        // когда результат пуст. Внутри обёртки всё та же известная команда.
        let cmd = spec
            .command
            .trim_start()
            .strip_prefix("@(")
            .unwrap_or(spec.command.trim_start());
        let known = cmd.starts_with("Get-")
            || cmd.starts_with("Test-")
            || cmd.starts_with("Restart-")
            || cmd.starts_with("Start-")
            || cmd.starts_with("Update-")
            || cmd.starts_with("Checkpoint-")
            || cmd.starts_with("Restore-")
            || cmd.starts_with("Remove-")
            || cmd.starts_with("Measure-")
            || cmd.starts_with("ipconfig")
            || cmd.starts_with("netsh")
            || cmd.starts_with("DISM")
            || cmd.starts_with("PrintBrm");
        assert!(known, "неизвестная команда в инструменте {}: {cmd}", spec.name);
    }
}
