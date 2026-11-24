//! Память помощника: какие действия помогали при какой неисправности.
//!
//! Записи накапливаются по итогам сессий: сценарий, действие, помогло ли оно.
//! При следующем обращении помощник подсказывает уже проверенные решения —
//! так же устроены «проверенные исправления» в Session Insights у TeamViewer.
//!
//! Память хранится локально и не покидает устройство, пока пользователь сам
//! не разрешит отправку в облачный сервис.

use super::scenario::Scenario;
use serde::{Deserialize, Serialize};

/// Предельное число записей; старые вытесняются.
const MAX_ENTRIES: usize = 500;

/// Итог применения действия.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Проверка после действия подтвердила, что проблема устранена.
    Helped,
    /// Проверка не подтвердила улучшения.
    DidNotHelp,
}

/// Одна запись об опыте применения действия.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FixEntry {
    /// Сценарий, в котором применялось действие.
    pub scenario: Scenario,
    /// Имя инструмента.
    pub tool: String,
    /// Итог.
    pub outcome: Outcome,
    /// Когда это было; хранится как число секунд, чтобы не зависеть от часового пояса.
    pub at: u64,
}

/// Подсказка для интерфейса: что стоит попробовать сначала.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    /// Имя инструмента.
    pub tool: String,
    /// Сколько раз это помогало.
    pub helped: u32,
    /// Сколько раз не помогало.
    pub failed: u32,
}

impl Suggestion {
    /// Доля успешных применений от нуля до единицы.
    ///
    /// При отсутствии применений возвращает ноль, а не деление на ноль.
    pub fn success_rate(&self) -> f64 {
        let total = self.helped + self.failed;
        if total == 0 {
            return 0.0;
        }
        self.helped as f64 / total as f64
    }

    /// Стоит ли предлагать действие: помогало чаще, чем нет.
    pub fn is_worth_trying(&self) -> bool {
        self.helped > self.failed
    }
}

/// Память помощника.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FixBook {
    entries: Vec<FixEntry>,
}

impl FixBook {
    /// Пустая память.
    pub fn new() -> Self {
        Self::default()
    }

    /// Число записей.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Есть ли записи.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Записывает итог применения действия.
    ///
    /// При переполнении вытесняется самая старая запись: свежий опыт полезнее.
    pub fn record(&mut self, scenario: Scenario, tool: &str, outcome: Outcome, at: u64) {
        self.entries.push(FixEntry {
            scenario,
            tool: tool.to_owned(),
            outcome,
            at,
        });
        if self.entries.len() > MAX_ENTRIES {
            self.entries.remove(0);
        }
    }

    /// Подсказки для сценария, упорядоченные по полезности.
    ///
    /// Сортировка идёт по числу успехов, затем по доле успеха, затем по имени:
    /// порядок должен быть устойчивым, иначе одинаковый опыт давал бы разный
    /// список от запуска к запуску.
    pub fn suggestions(&self, scenario: Scenario) -> Vec<Suggestion> {
        let mut stats: std::collections::BTreeMap<&str, (u32, u32)> = Default::default();
        for entry in self.entries.iter().filter(|e| e.scenario == scenario) {
            let slot = stats.entry(entry.tool.as_str()).or_insert((0, 0));
            match entry.outcome {
                Outcome::Helped => slot.0 += 1,
                Outcome::DidNotHelp => slot.1 += 1,
            }
        }
        let mut list: Vec<Suggestion> = stats
            .into_iter()
            .map(|(tool, (helped, failed))| Suggestion {
                tool: tool.to_owned(),
                helped,
                failed,
            })
            .collect();
        list.sort_by(|a, b| {
            b.helped
                .cmp(&a.helped)
                .then_with(|| {
                    b.success_rate()
                        .partial_cmp(&a.success_rate())
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| a.tool.cmp(&b.tool))
        });
        list
    }

    /// Действия, которые стоит предложить первыми при следующем обращении.
    pub fn worth_trying(&self, scenario: Scenario) -> Vec<Suggestion> {
        self.suggestions(scenario)
            .into_iter()
            .filter(|s| s.is_worth_trying())
            .collect()
    }

    /// Очищает память.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}
