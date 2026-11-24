//! Учёт расхода токенов и оценка стоимости обращений.
//!
//! Расход считается локально и хранится рядом с настройками. Это основа для
//! будущего личного кабинета: когда появится сервер учёта, те же счётчики
//! будут синхронизироваться с ним, а пока пользователь видит расход сам.

use serde::{Deserialize, Serialize};

/// Тариф провайдера в рублях за тысячу токенов.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pricing {
    /// Стоимость тысячи входных токенов.
    pub input_per_1k: f64,
    /// Стоимость тысячи выходных токенов.
    pub output_per_1k: f64,
}

impl Pricing {
    /// Бесплатный тариф: локальная модель не тарифицируется.
    pub const FREE: Self = Self {
        input_per_1k: 0.0,
        output_per_1k: 0.0,
    };

    /// Оценка стоимости обращения.
    pub fn estimate(&self, input_tokens: u64, output_tokens: u64) -> f64 {
        let input = self.input_per_1k * input_tokens as f64 / 1000.0;
        let output = self.output_per_1k * output_tokens as f64 / 1000.0;
        input + output
    }

    /// Бесплатен ли тариф.
    pub fn is_free(&self) -> bool {
        self.input_per_1k == 0.0 && self.output_per_1k == 0.0
    }
}

/// Накопленный расход за всё время работы.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    /// Число обращений к модели.
    pub requests: u64,
    /// Израсходовано входных токенов.
    pub input_tokens: u64,
    /// Израсходовано выходных токенов.
    pub output_tokens: u64,
    /// Оценка стоимости в рублях.
    pub cost: f64,
}

impl Usage {
    /// Учитывает одно обращение.
    pub fn record(&mut self, input_tokens: u64, output_tokens: u64, pricing: &Pricing) {
        self.requests += 1;
        self.input_tokens += input_tokens;
        self.output_tokens += output_tokens;
        self.cost += pricing.estimate(input_tokens, output_tokens);
    }

    /// Всего израсходовано токенов.
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens + self.output_tokens
    }

    /// Превышен ли заданный предел расходов.
    ///
    /// Нулевой или отрицательный предел означает отсутствие ограничения.
    pub fn exceeds(&self, limit: f64) -> bool {
        limit > 0.0 && self.cost >= limit
    }

    /// Остаток бюджета; `None`, если предел не задан.
    pub fn remaining(&self, limit: f64) -> Option<f64> {
        if limit <= 0.0 {
            return None;
        }
        Some((limit - self.cost).max(0.0))
    }
}

/// Оценка числа токенов по длине текста.
///
/// Точный подсчёт возможен только токенизатором модели. Здесь применяется
/// общепринятая оценка: около четырёх символов на токен для русского текста
/// даёт завышение, поэтому берётся три символа — запас в сторону ограничения
/// расхода, а не в сторону его превышения.
pub fn estimate_tokens(text: &str) -> u64 {
    const CHARS_PER_TOKEN: u64 = 3;
    let chars = text.chars().count() as u64;
    chars.div_ceil(CHARS_PER_TOKEN)
}

/// Бесплатный тариф для локальных моделей.
pub fn pricing_for_local() -> Pricing {
    Pricing::FREE
}
