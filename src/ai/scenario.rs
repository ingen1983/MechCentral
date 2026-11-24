//! Распознавание жалобы пользователя и порядок диагностики.
//!
//! Пользователь описывает проблему обычными словами («не печатает принтер»),
//! а помощник выбирает сценарий и последовательность проверок. На этом этапе
//! выполняются только безопасные чтения: изменения предлагаются отдельно.

use serde::{Deserialize, Serialize};

/// Типовой сценарий обращения.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scenario {
    Printer,
    Scanner,
    AppNotStarting,
    NoSound,
    NoNetwork,
    LowDisk,
    SlowComputer,
    SuspectedMalware,
    UpdateProblems,
    BlueScreen,
    /// Нет изображения: подключение есть, но экран не показывается.
    ///
    /// Самая частая жалоба на RustDesk: «Connected, waiting for image...»
    /// (upstream issue #5609 — 88 комментариев).
    NoImage,
    /// Жалоба не распознана: помощник уточнит вопрос у пользователя.
    Unknown,
}

impl Scenario {
    /// Название сценария для интерфейса.
    pub fn title(self) -> &'static str {
        match self {
            Self::Printer => "Печать",
            Self::Scanner => "Сканер",
            Self::AppNotStarting => "Запуск программы",
            Self::NoSound => "Звук",
            Self::NoNetwork => "Сеть и интернет",
            Self::LowDisk => "Место на диске",
            Self::SlowComputer => "Быстродействие",
            Self::SuspectedMalware => "Вирус или майнер",
            Self::UpdateProblems => "Обновления Windows",
            Self::BlueScreen => "Сбои и синие экраны",
            Self::NoImage => "Нет изображения экрана",
            Self::Unknown => "Не распознано",
        }
    }

    /// Порядок безопасных проверок для сценария.
    ///
    /// Возвращаются только инструменты чтения, не требующие аргументов:
    /// значения вроде имени принтера заранее неизвестны, а подставлять метку
    /// как есть нельзя — команда выполнится с мусором вместо имени.
    /// Проверка этого закреплена тестом.
    pub fn runbook(self) -> &'static [&'static str] {
        match self {
            Self::Printer => &["print.get_spooler", "print.get_status"],
            Self::Scanner => &["scan.get_service", "scan.get_devices"],
            Self::AppNotStarting => &["app.get_errors", "app.get_sidebyside"],
            Self::NoSound => &["audio.get_services", "audio.get_devices"],
            Self::NoNetwork => &["net.get_adapters", "net.get_ip_config"],
            Self::LowDisk => &["disk.get_volumes", "disk.analyze_component_store"],
            Self::SlowComputer => &["perf.get_memory", "perf.get_top_processes", "perf.get_startup"],
            Self::SuspectedMalware => &["app.get_defender_status", "perf.get_top_processes"],
            Self::UpdateProblems => &["update.get_history", "update.scan_health"],
            Self::BlueScreen => &["sys.get_bsod", "sys.get_critical_events"],
            // Подключение состоялось, но картинки нет: проверяем графическую
            // подсистему и состояние сеанса — чаще всего дело в драйвере,
            // в заблокированном или отключённом сеансе, либо в мониторе.
            Self::NoImage => &[
                "display.get_gpu",
                "session.get_state",
                "session.get_locked",
                "display.get_graphics_errors",
            ],
            Self::Unknown => &["sys.get_critical_events"],
        }
    }
}

/// Слова-признаки для каждого сценария, проверяются по порядку.
///
/// Порядок важен: сначала идут более конкретные сценарии, иначе общее слово
/// («программа») перехватило бы жалобу про принтер.
const KEYWORDS: &[(Scenario, &[&str])] = &[
    (
        Scenario::NoImage,
        &[
            "нет изображения",
            "чёрный экран",
            "черный экран",
            "нет картинки",
            "не видно экран",
            "waiting for image",
            "серый экран",
            "белый экран",
        ],
    ),
    (Scenario::Printer, &["принтер", "печат", "print", "spooler"]),
    (Scenario::Scanner, &["сканер", "сканир", "скан "]),
    (Scenario::BlueScreen, &["синий экран", "bsod", "перезагружается", "выключается"]),
    (Scenario::SuspectedMalware, &["вирус", "майнер", "баннер", "реклама в браузере", "шифровальщик"]),
    (Scenario::UpdateProblems, &["обновлен", "windows update", "центр обновления"]),
    (Scenario::NoSound, &["звук", "аудио", "динамик", "наушник", "микрофон"]),
    (Scenario::NoNetwork, &["интернет", "сеть", "сети", "вайфай", "wifi", "wi-fi", "роутер"]),
    (Scenario::LowDisk, &["место на диск", "мало места", "диск заполнен", "переполнен"]),
    (Scenario::SlowComputer, &["тормоз", "медленн", "медленно", "грузит", "быстродейств", "зависает"]),
    (Scenario::AppNotStarting, &["не запускается", "не открывается", "вылетает", "программ", "приложени"]),
];

/// Определяет сценарий по тексту жалобы.
///
/// Сравнение идёт по нижнему регистру; при отсутствии совпадений сценарий
/// считается нераспознанным, и помощник должен задать уточняющий вопрос.
pub fn detect(complaint: &str) -> Scenario {
    let text = complaint.to_lowercase();
    for (scenario, words) in KEYWORDS {
        if words.iter().any(|w| text.contains(w)) {
            return *scenario;
        }
    }
    Scenario::Unknown
}

/// Требует ли сценарий уточнения у пользователя.
pub fn needs_clarification(scenario: Scenario) -> bool {
    scenario == Scenario::Unknown
}

/// Уточняющий вопрос, когда жалоба не распознана.
pub fn clarification_question() -> &'static str {
    "Что именно не работает: принтер, сканер, звук, интернет, запуск программы \
     или компьютер стал медленнее?"
}
