//! Подготовка точки отката перед изменением системы.
//!
//! Перед действием, которое меняет настройки компьютера, помощник создаёт
//! возможность вернуться назад. Для разных изменений подходит разный способ:
//! точка восстановления, резервная копия настроек печати или выгрузка
//! драйверов. Если откат подготовить не удалось, действие не отменяется
//! автоматически, но пользователь получает предупреждение и решает сам.

use serde::{Deserialize, Serialize};

/// Способ отката, соответствующий характеру изменения.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UndoKind {
    /// Точка восстановления Windows.
    RestorePoint,
    /// Копия конфигурации печати.
    PrintBackup,
    /// Выгрузка установленных драйверов.
    DriverExport,
    /// Копия ветви реестра.
    RegistryExport,
    /// Откат не предусмотрен: изменение не затрагивает сохраняемое состояние.
    None,
}

/// Заготовка отката: что выполнить и чем вернуть состояние.
///
/// Подготовка и возврат выполняются инструментами из реестра: помощник не
/// запускает произвольные команды, даже когда готовит откат.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UndoPlan {
    /// Способ отката.
    pub kind: UndoKind,
    /// Инструмент реестра, подготавливающий откат.
    pub prepare_tool: Option<String>,
    /// Инструмент реестра, возвращающий состояние.
    pub restore_tool: Option<String>,
    /// Что именно будет затронуто; показывается пользователю.
    pub description: String,
}

impl UndoPlan {
    /// Подготавливается ли откат перед изменением.
    pub fn is_prepared(&self) -> bool {
        self.kind != UndoKind::None
    }
}

/// Инструмент, требующий точки отката, и способ её создания.
///
/// Поля статические: правила заданы в коде. Наружу отдаётся готовый
/// `UndoPlan` с собственными строками, чтобы его можно было передать в
/// интерфейс и сохранить в журнале.
struct UndoRule {
    /// Имя инструмента из реестра.
    tool: &'static str,
    kind: UndoKind,
    prepare_tool: Option<&'static str>,
    restore_tool: Option<&'static str>,
    description: &'static str,
}

/// Правила отката для изменяющих инструментов.
///
/// Заданы в коде, а не выводятся из ответа модели: способ возврата состояния
/// должен определяться характером изменения, а не предложением модели.
const RULES: &[UndoRule] = &[
    UndoRule {
        tool: "print.clear_queue",
        kind: UndoKind::PrintBackup,
        prepare_tool: Some("snapshot.backup_printers"),
        restore_tool: None,
        description: "Копия настроек печати перед очисткой очереди",
    },
    UndoRule {
        tool: "disk.cleanup_component_store",
        kind: UndoKind::RestorePoint,
        prepare_tool: Some("snapshot.create_restore_point"),
        restore_tool: Some("snapshot.restore_latest"),
        description: "Точка восстановления перед очисткой хранилища компонентов",
    },
    UndoRule {
        tool: "net.reset_winsock",
        kind: UndoKind::RestorePoint,
        prepare_tool: Some("snapshot.create_restore_point"),
        restore_tool: Some("snapshot.restore_latest"),
        description: "Точка восстановления перед сбросом стека Winsock",
    },
    UndoRule {
        tool: "print.restart_spooler",
        kind: UndoKind::None,
        prepare_tool: None,
        restore_tool: None,
        description: "Перезапуск службы не изменяет сохраняемое состояние",
    },
    UndoRule {
        tool: "scan.restart_service",
        kind: UndoKind::None,
        prepare_tool: None,
        restore_tool: None,
        description: "Перезапуск службы не изменяет сохраняемое состояние",
    },
    UndoRule {
        tool: "audio.restart_services",
        kind: UndoKind::None,
        prepare_tool: None,
        restore_tool: None,
        description: "Перезапуск службы не изменяет сохраняемое состояние",
    },
    UndoRule {
        tool: "net.flush_dns",
        kind: UndoKind::None,
        prepare_tool: None,
        restore_tool: None,
        description: "Кэш DNS заполняется заново сам",
    },
    UndoRule {
        tool: "app.update_signatures",
        kind: UndoKind::None,
        prepare_tool: None,
        restore_tool: None,
        description: "Обновление баз не требует возврата состояния",
    },
    UndoRule {
        tool: "app.quick_scan",
        kind: UndoKind::None,
        prepare_tool: None,
        restore_tool: None,
        description: "Проверка ничего не меняет",
    },
];


/// Возвращает способ отката для инструмента.
///
/// Для изменяющего инструмента без правила возвращается `None`, и вызывающая
/// сторона должна предупредить пользователя, а не делать вид, что откат есть.
pub fn plan_for(tool: &str) -> Option<UndoPlan> {
    RULES.iter().find(|r| r.tool == tool).map(|r| UndoPlan {
        kind: r.kind,
        prepare_tool: r.prepare_tool.map(str::to_owned),
        restore_tool: r.restore_tool.map(str::to_owned),
        description: r.description.to_owned(),
    })
}

/// Есть ли у инструмента описанный способ отката.
pub fn has_plan(tool: &str) -> bool {
    plan_for(tool).is_some()
}

/// Инструменты, для которых описан откат.
pub fn covered_tools() -> Vec<&'static str> {
    RULES.iter().map(|r| r.tool).collect()
}

/// Предупреждение для изменения, у которого нет способа возврата.
pub fn missing_plan_warning(tool: &str) -> String {
    format!(
        "Для действия «{tool}» способ возврата не описан. \
         Выполняйте его, если готовы устранить последствия вручную."
    )
}