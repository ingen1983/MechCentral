//! Голосовой ввод жалобы.
//!
//! Пользователь может не разбираться в терминах: ему проще сказать «принтер
//! не печатает», чем искать нужный пункт. Модуль отвечает за превращение
//! сказанного в текст, который затем разбирает распознавание сценария.
//!
//! Распознавание выполняется на клиенте: запись голоса — это данные о
//! человеке, и по умолчанию они не отправляются наружу. Если пользователь
//! сам выбрал облачный сервис распознавания, запись уходит туда — и это
//! требует отдельного согласия, как и для моделей.

use serde::{Deserialize, Serialize};

/// Состояние записи голоса.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingState {
    /// Запись не идёт.
    Idle,
    /// Идёт запись.
    Recording,
    /// Запись остановлена, идёт распознавание.
    Recognizing,
    /// Текст получен.
    Done,
    /// Не удалось распознать.
    Failed,
}

/// Настройки голосового ввода.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceConfig {
    /// Включён ли голосовой ввод.
    pub enabled: bool,
    /// Предельная длительность записи в секундах.
    pub max_seconds: u32,
    /// Разрешено ли отправлять запись во внешний сервис распознавания.
    pub allow_remote: bool,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            // Голосовой ввод выключен, пока пользователь сам его не включит:
            // микрофон — чувствительная возможность.
            enabled: false,
            max_seconds: 30,
            allow_remote: false,
        }
    }
}

impl VoiceConfig {
    /// Можно ли начать запись при текущих настройках.
    pub fn can_record(&self) -> bool {
        self.enabled
    }

    /// Уходит ли запись за пределы устройства.
    pub fn leaves_device(&self) -> bool {
        self.allow_remote
    }

    /// Допустима ли такая длительность записи.
    ///
    /// Предел включителен: запись ровно в `max_seconds` секунд допустима.
    pub fn within_limit(&self, seconds: u32) -> bool {
        seconds > 0 && seconds <= self.max_seconds
    }
}

/// Результат распознавания речи.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transcription {
    /// Распознанный текст.
    pub text: String,
    /// Уверенность распознавания от нуля до единицы, если она известна.
    pub confidence: Option<f32>,
}

impl Transcription {
    /// Создаёт результат без оценки уверенности.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            confidence: None,
        }
    }

    /// Создаёт результат с оценкой уверенности.
    pub fn with_confidence(text: impl Into<String>, confidence: f32) -> Self {
        Self {
            text: text.into(),
            confidence: Some(confidence.clamp(0.0, 1.0)),
        }
    }

    /// Достаточно ли надёжен результат, чтобы на него опираться.
    ///
    /// При отсутствии оценки считается, что результат пригоден: не все
    /// движки распознавания её возвращают.
    pub fn is_reliable(&self, threshold: f32) -> bool {
        match self.confidence {
            Some(value) => value >= threshold,
            None => true,
        }
    }

    /// Пригоден ли текст для разбора: он не пустой и не состоит из пробелов.
    pub fn is_usable(&self) -> bool {
        !self.text.trim().is_empty()
    }
}

/// Состояние голосового ввода в интерфейсе.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceSession {
    state: RecordingState,
    config: VoiceConfig,
    elapsed_seconds: u32,
}

impl VoiceSession {
    /// Создаёт сессию с настройками.
    pub fn new(config: VoiceConfig) -> Self {
        Self {
            state: RecordingState::Idle,
            config,
            elapsed_seconds: 0,
        }
    }

    /// Текущее состояние.
    pub fn state(&self) -> RecordingState {
        self.state
    }

    /// Настройки.
    pub fn config(&self) -> &VoiceConfig {
        &self.config
    }

    /// Длительность текущей записи.
    pub fn elapsed_seconds(&self) -> u32 {
        self.elapsed_seconds
    }

    /// Начинает запись.
    ///
    /// Отказывает, если ввод выключен или запись уже идёт: лучше явная
    /// ошибка, чем непонятное поведение микрофона.
    pub fn start(&mut self) -> Result<(), String> {
        if !self.config.can_record() {
            return Err("Голосовой ввод выключен в настройках".to_owned());
        }
        if self.state == RecordingState::Recording {
            return Err("Запись уже идёт".to_owned());
        }
        self.state = RecordingState::Recording;
        self.elapsed_seconds = 0;
        Ok(())
    }

    /// Отмечает прошедшую секунду записи.
    ///
    /// По достижении предела запись останавливается сама: удержание
    /// микрофона дольше обещанного недопустимо.
    pub fn tick(&mut self) -> bool {
        if self.state != RecordingState::Recording {
            return false;
        }
        self.elapsed_seconds += 1;
        // Запись идёт ровно до предела включительно: на его достижении
        // микрофон закрывается сам, а не «ещё на секунду».
        if self.elapsed_seconds >= self.config.max_seconds {
            self.state = RecordingState::Recognizing;
            return true;
        }
        false
    }

    /// Останавливает запись и переходит к распознаванию.
    pub fn stop(&mut self) -> Result<(), String> {
        if self.state != RecordingState::Recording {
            return Err("Запись не идёт".to_owned());
        }
        if self.elapsed_seconds == 0 {
            self.state = RecordingState::Failed;
            return Err("Запись пустая".to_owned());
        }
        self.state = RecordingState::Recognizing;
        Ok(())
    }

    /// Принимает результат распознавания.
    pub fn finish(&mut self, transcription: &Transcription) -> Result<String, String> {
        if !transcription.is_usable() {
            self.state = RecordingState::Failed;
            return Err("Речь не распознана".to_owned());
        }
        self.state = RecordingState::Done;
        Ok(transcription.text.trim().to_owned())
    }

    /// Отмечает неудачу распознавания.
    pub fn fail(&mut self) {
        self.state = RecordingState::Failed;
    }

    /// Возвращает сессию в исходное состояние.
    pub fn reset(&mut self) {
        self.state = RecordingState::Idle;
        self.elapsed_seconds = 0;
    }
}
