//! Реестр именованных инструментов диагностики и ремонта.
//!
//! Модель выбирает инструмент по имени и передаёт типизированные аргументы;
//! произвольный код не исполняется. Шаблоны команд фиксированы, подстановка
//! значений идёт только после проверки в `tier::check_args`.

use super::tier::{check_args, ActionTier};
use serde::Serialize;
use std::collections::BTreeMap;

/// Описание одного инструмента, доступного помощнику.
///
/// Таблица статическая: значения заданы в коде и не приходят извне,
/// поэтому десериализация не поддерживается намеренно.
#[derive(Debug, Clone, Serialize)]
pub struct ToolSpec {
    /// Имя, по которому модель вызывает инструмент.
    pub name: &'static str,
    /// Уровень риска; определяет порядок подтверждения.
    pub tier: ActionTier,
    /// Назначение инструмента для модели.
    pub summary: &'static str,
    /// Шаблон команды; подстановки имеют вид {arg}.
    pub command: &'static str,
    /// Аргументы, без которых вызов недопустим.
    pub required_args: &'static [&'static str],
    /// Инструмент для проверки результата после изменения.
    pub verify_with: Option<&'static str>,
    /// Требуется ли перезагрузка, чтобы изменение вступило в силу.
    pub requires_reboot: bool,
}

/// Все инструменты с их уровнями риска.
///
/// Жёсткий список вместо генерации команд: модель не может выйти за его
/// пределы, а проверяющий видит полный набор разрешённых действий.
pub const TOOLS: &[ToolSpec] = &[
    // --- Печать ---
    ToolSpec {
        name: "print.get_status",
        tier: ActionTier::ReadOnly,
        summary: "Состояние принтеров, их драйверов и портов",
        command: "@(Get-Printer -ErrorAction SilentlyContinue | Select-Object Name,PrinterStatus,DriverName,PortName) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "print.get_jobs",
        tier: ActionTier::ReadOnly,
        summary: "Очередь заданий указанного принтера",
        command: "@(Get-PrintJob -PrinterName '{printer}' | Select-Object Id,DocumentName,JobStatus) | ConvertTo-Json -Compress",
        required_args: &["printer"],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "print.get_spooler",
        tier: ActionTier::ReadOnly,
        summary: "Состояние службы диспетчера печати",
        command: "@(Get-Service -Name Spooler | Select-Object Name,Status,StartType) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "print.restart_spooler",
        tier: ActionTier::Reversible,
        summary: "Перезапуск службы диспетчера печати",
        command: "Restart-Service -Name Spooler -Force",
        required_args: &[],
        verify_with: Some("print.get_spooler"),
        requires_reboot: false,
    },
    ToolSpec {
        name: "print.clear_queue",
        tier: ActionTier::ConfirmRequired,
        summary: "Удаление всех заданий из очереди принтера",
        command: "Get-PrintJob -PrinterName '{printer}' | Remove-PrintJob",
        required_args: &["printer"],
        verify_with: Some("print.get_jobs"),
        requires_reboot: false,
    },
    // --- Сканер ---
    ToolSpec {
        name: "scan.get_service",
        tier: ActionTier::ReadOnly,
        summary: "Состояние службы образов (WIA)",
        command: "@(Get-Service -Name stisvc | Select-Object Name,Status,StartType) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "scan.get_devices",
        tier: ActionTier::ReadOnly,
        summary: "Устройства класса Image и их состояние",
        command: "@(Get-PnpDevice -Class Image | Select-Object FriendlyName,Status,InstanceId) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "scan.restart_service",
        tier: ActionTier::Reversible,
        summary: "Перезапуск службы образов (WIA)",
        command: "Restart-Service -Name stisvc -Force",
        required_args: &[],
        verify_with: Some("scan.get_service"),
        requires_reboot: false,
    },
    // --- Запуск программ ---
    ToolSpec {
        name: "app.get_errors",
        tier: ActionTier::ReadOnly,
        summary: "Последние ошибки приложений из журнала Application",
        command: "@(Get-WinEvent -FilterHashtable @{LogName='Application'; Id=1000} -MaxEvents 20 -ErrorAction SilentlyContinue | Select-Object TimeCreated,Message) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "app.get_sidebyside",
        tier: ActionTier::ReadOnly,
        summary: "Ошибки SideBySide (несовместимость библиотек)",
        command: "@(Get-WinEvent -FilterHashtable @{LogName='Application'; ProviderName='SideBySide'} -MaxEvents 20 -ErrorAction SilentlyContinue | Select-Object TimeCreated,Message) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "app.get_defender_status",
        tier: ActionTier::ReadOnly,
        summary: "Состояние защиты и обнаруженные угрозы",
        command: "@(Get-MpComputerStatus | Select-Object AntivirusEnabled,RealTimeProtectionEnabled,AntivirusSignatureLastUpdated) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "app.update_signatures",
        tier: ActionTier::Reversible,
        summary: "Обновление антивирусных баз",
        command: "Update-MpSignature",
        required_args: &[],
        verify_with: Some("app.get_defender_status"),
        requires_reboot: false,
    },
    ToolSpec {
        name: "app.quick_scan",
        tier: ActionTier::Reversible,
        summary: "Быстрая проверка на вредоносное ПО",
        command: "Start-MpScan -ScanType QuickScan",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    // --- Звук ---
    ToolSpec {
        name: "audio.get_services",
        tier: ActionTier::ReadOnly,
        summary: "Состояние служб звука",
        command: "@(Get-Service -Name Audiosrv,AudioEndpointBuilder | Select-Object Name,Status,StartType) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "audio.get_devices",
        tier: ActionTier::ReadOnly,
        summary: "Аудиоустройства и их состояние",
        command: "@(Get-PnpDevice -Class AudioEndpoint,Media | Select-Object FriendlyName,Status) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "audio.restart_services",
        tier: ActionTier::Reversible,
        summary: "Перезапуск служб звука",
        command: "Restart-Service -Name Audiosrv -Force",
        required_args: &[],
        verify_with: Some("audio.get_services"),
        requires_reboot: false,
    },
    // --- Сеть ---
    ToolSpec {
        name: "net.get_adapters",
        tier: ActionTier::ReadOnly,
        summary: "Сетевые адаптеры и их состояние",
        command: "@(Get-NetAdapter | Select-Object Name,Status,LinkSpeed) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "net.get_ip_config",
        tier: ActionTier::ReadOnly,
        summary: "IP-адреса, шлюз и DNS",
        command: "@(Get-NetIPConfiguration | Select-Object InterfaceAlias,IPv4Address,IPv4DefaultGateway,DNSServer) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "net.test_connection",
        tier: ActionTier::ReadOnly,
        summary: "Проверка доступности узла и порта",
        command: "@(Test-NetConnection -ComputerName '{host}' -Port {port} | Select-Object ComputerName,RemotePort,TcpTestSucceeded) | ConvertTo-Json -Compress",
        required_args: &["host", "port"],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "net.flush_dns",
        tier: ActionTier::Reversible,
        summary: "Сброс кэша DNS",
        command: "ipconfig /flushdns",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "net.reset_winsock",
        tier: ActionTier::ConfirmRequired,
        summary: "Сброс стека Winsock (требует перезагрузки)",
        command: "netsh winsock reset",
        required_args: &[],
        // Сброс вступает в силу после перезагрузки, поэтому проверяется
        // состояние адаптеров: до перезагрузки оно ещё прежнее.
        verify_with: Some("net.get_adapters"),
        requires_reboot: true,
    },
    // --- Диск ---
    ToolSpec {
        name: "disk.get_volumes",
        tier: ActionTier::ReadOnly,
        summary: "Тома, их размер и свободное место",
        command: "@(Get-Volume | Select-Object DriveLetter,FileSystemLabel,Size,SizeRemaining) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "disk.analyze_component_store",
        tier: ActionTier::ReadOnly,
        summary: "Анализ хранилища компонентов Windows",
        command: "DISM /Online /Cleanup-Image /AnalyzeComponentStore",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "disk.cleanup_component_store",
        tier: ActionTier::ConfirmRequired,
        summary: "Очистка хранилища компонентов Windows",
        command: "DISM /Online /Cleanup-Image /StartComponentCleanup",
        required_args: &[],
        verify_with: Some("disk.get_volumes"),
        requires_reboot: false,
    },
    // --- Производительность ---
    ToolSpec {
        name: "perf.get_top_processes",
        tier: ActionTier::ReadOnly,
        summary: "Процессы с наибольшей загрузкой процессора",
        command: "@(Get-Process | Sort-Object CPU -Descending | Select-Object -First 15 Name,CPU,WorkingSet) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "perf.get_memory",
        tier: ActionTier::ReadOnly,
        summary: "Использование оперативной памяти",
        command: "@(Get-CimInstance Win32_OperatingSystem | Select-Object FreePhysicalMemory,TotalVisibleMemorySize) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "perf.get_startup",
        tier: ActionTier::ReadOnly,
        summary: "Программы в автозапуске",
        command: "@(Get-CimInstance Win32_StartupCommand | Select-Object Name,Command,Location) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    // --- Обновления Windows ---
    ToolSpec {
        name: "update.get_history",
        tier: ActionTier::ReadOnly,
        summary: "Последние события установки обновлений",
        command: "@(Get-WinEvent -LogName 'Microsoft-Windows-WindowsUpdateClient/Operational' -MaxEvents 30 -ErrorAction SilentlyContinue | Select-Object TimeCreated,Id,Message) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "update.scan_health",
        tier: ActionTier::ReadOnly,
        summary: "Проверка целостности образа Windows",
        command: "DISM /Online /Cleanup-Image /ScanHealth",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    // --- Изображение и графическая подсистема ---
    ToolSpec {
        name: "display.get_gpu",
        tier: ActionTier::ReadOnly,
        summary: "Видеоадаптеры, версии драйверов и их состояние",
        command: "@(Get-CimInstance Win32_VideoController | Select-Object Name,DriverVersion,DriverDate,Status,CurrentHorizontalResolution,CurrentVerticalResolution) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "display.get_monitors",
        tier: ActionTier::ReadOnly,
        summary: "Подключённые мониторы и их состояние",
        command: "@(Get-CimInstance -Namespace root\\wmi -ClassName WmiMonitorBasicDisplayParams -ErrorAction SilentlyContinue | Select-Object InstanceName,Active) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "session.get_state",
        tier: ActionTier::ReadOnly,
        summary: "Состояние сеансов пользователей: активен, заблокирован, отключён",
        command: "@(Get-CimInstance Win32_LogonSession | Where-Object { $_.LogonType -in 2,10 } | Select-Object LogonId,LogonType,StartTime) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "session.get_locked",
        tier: ActionTier::ReadOnly,
        summary: "Признак заблокированного рабочего стола",
        command: "@(Get-Process LogonUI -ErrorAction SilentlyContinue | Select-Object -First 1 Name,Id) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "display.get_graphics_errors",
        tier: ActionTier::ReadOnly,
        summary: "Ошибки графической подсистемы в системном журнале",
        command: "@(Get-WinEvent -FilterHashtable @{LogName='System'; ProviderName='Display'} -MaxEvents 20 -ErrorAction SilentlyContinue | Select-Object TimeCreated,Id,Message) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    // --- Подготовка отката ---
    ToolSpec {
        name: "snapshot.create_restore_point",
        tier: ActionTier::Reversible,
        summary: "Создать точку восстановления перед изменением системы",
        command: "Checkpoint-Computer -Description 'JTEK-Remote: перед изменением' -RestorePointType MODIFY_SETTINGS",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "snapshot.backup_printers",
        tier: ActionTier::Reversible,
        summary: "Сохранить настройки печати перед изменением",
        command: "PrintBrm.exe -b -f \"$env:TEMP\\jtek-printers.printerExport\"",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "snapshot.list_restore_points",
        tier: ActionTier::ReadOnly,
        summary: "Список доступных точек восстановления",
        command: "@(Get-ComputerRestorePoint -ErrorAction SilentlyContinue | Select-Object SequenceNumber,Description,CreationTime) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "snapshot.restore_latest",
        tier: ActionTier::ConfirmRequired,
        summary: "Вернуть систему к последней точке восстановления",
        command: "Restore-Computer -RestorePoint (Get-ComputerRestorePoint | Sort-Object -Property SequenceNumber -Descending | Select-Object -First 1).SequenceNumber",
        required_args: &[],
        verify_with: Some("snapshot.list_restore_points"),
        requires_reboot: true,
    },
    // --- Системный журнал ---
    ToolSpec {
        name: "sys.get_critical_events",
        tier: ActionTier::ReadOnly,
        summary: "Критические и ошибочные события системного журнала",
        command: "@(Get-WinEvent -FilterHashtable @{LogName='System'; Level=1,2} -MaxEvents 30 -ErrorAction SilentlyContinue | Select-Object TimeCreated,Id,ProviderName,Message) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
    ToolSpec {
        name: "sys.get_bsod",
        tier: ActionTier::ReadOnly,
        summary: "Сведения о неожиданных перезагрузках и сбоях",
        command: "@(Get-WinEvent -FilterHashtable @{LogName='System'; ProviderName='Microsoft-Windows-WER-SystemErrorReporting'} -MaxEvents 10 -ErrorAction SilentlyContinue | Select-Object TimeCreated,Message) | ConvertTo-Json -Compress",
        required_args: &[],
        verify_with: None,
        requires_reboot: false,
    },
];

/// Находит инструмент по имени.
pub fn find(name: &str) -> Option<&'static ToolSpec> {
    TOOLS.iter().find(|t| t.name == name)
}

/// Имена всех инструментов в порядке объявления.
pub fn names() -> Vec<&'static str> {
    TOOLS.iter().map(|t| t.name).collect()
}

/// Готовит команду к исполнению, подставляя проверенные аргументы.
///
/// Ошибка возвращается, если обязательный аргумент отсутствует, значение
/// содержит синтаксис оболочки или в шаблоне осталась неподставленная метка.
pub fn render(spec: &ToolSpec, args: &BTreeMap<String, String>) -> Result<String, String> {
    check_args(args)?;
    let mut command = spec.command.to_owned();
    for name in spec.required_args {
        let value = args
            .get(*name)
            .ok_or_else(|| format!("Не задан обязательный аргумент '{name}'"))?;
        command = command.replace(&format!("{{{name}}}"), value);
    }
    if find_placeholder(&command).is_some() {
        return Err("В шаблоне команды осталась неподставленная метка".to_owned());
    }
    Ok(command)
}

/// Ищет метку вида `{имя}`, оставшуюся после подстановки.
///
/// Обычные фигурные скобки PowerShell (хеш-таблицы `@{...}`) метками не являются,
/// поэтому проверяется именно сочетание скобок с именем аргумента.
pub fn find_placeholder(command: &str) -> Option<String> {
    let bytes = command.as_bytes();
    let mut index = 0;
    while let Some(open) = command[index..].find('{') {
        let start = index + open + 1;
        let mut end = start;
        while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
            end += 1;
        }
        if end > start && end < bytes.len() && bytes[end] == b'}' {
            return Some(command[start..end].to_owned());
        }
        index = start;
    }
    None
}

/// Краткий каталог инструментов для передачи модели в системном запросе.
pub fn describe_for_model() -> String {
    TOOLS
        .iter()
        .map(|t| {
            format!(
                "- {} [{}]: {}",
                t.name,
                match t.tier {
                    ActionTier::ReadOnly => "чтение",
                    ActionTier::Reversible => "обратимо",
                    ActionTier::ConfirmRequired => "требует подтверждения",
                    ActionTier::Forbidden => "запрещено",
                },
                t.summary
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}