import 'dart:convert';

import 'package:flutter_hbb/models/platform_model.dart';

/// Мост к ИИ-помощнику.
///
/// Все ответы приходят в формате JSON: интерфейс не зависит от того, как
/// устроены структуры внутри Rust. Если помощник выключен в сборке, функции
/// возвращают пустой ответ, и панель просто не показывается.
class AiBridge {
  /// Доступен ли помощник в этой сборке.
  ///
  /// Проверяется один раз: состояние не меняется во время работы.
  static bool? _available;

  static Future<bool> isAvailable() async {
    if (_available != null) return _available!;
    final raw = await bind.aiStatus();
    if (raw.isEmpty) return _available = false;
    // Сборка без помощника тоже отвечает: так состояние единообразно, а
    // «предлагается ли помощник» сообщается отдельным признаком offered.
    // Показывать панель можно только когда сборка собрана с помощником.
    try {
      final decoded = jsonDecode(raw);
      _available = decoded is Map && decoded['offered'] == true;
    } catch (_) {
      _available = false;
    }
    return _available!;
  }

  /// Состояние помощника: включён ли, режим, куда уходят данные.
  static Future<Map<String, dynamic>> status() async {
    return _decode(await bind.aiStatus());
  }

  /// Список сервисов для выбора модели.
  static Future<List<Map<String, dynamic>>> providers() async {
    final raw = await bind.aiProviders();
    if (raw.isEmpty) return [];
    final value = jsonDecode(raw);
    if (value is! List) return [];
    return value.cast<Map<String, dynamic>>();
  }

  /// Сохраняет ключ пользователя. Ключ остаётся на его компьютере.
  static Future<Map<String, dynamic>> setKey(String presetId, String key) async {
    return _decode(await bind.aiSetKey(presetId: presetId, key: key));
  }

  /// Удаляет ключ сервиса.
  static Future<Map<String, dynamic>> removeKey(String presetId) async {
    return _decode(await bind.aiRemoveKey(presetId: presetId));
  }

  /// Показывает, какие ключи заданы, не раскрывая их.
  static Future<Map<String, dynamic>> keysOverview() async {
    return _decode(await bind.aiKeysOverview());
  }

  /// Напоминание о том, куда уйдут данные для выбранного сервиса.
  static Future<String> ownershipNotice(String presetId) async {
    return await bind.aiOwnershipNotice(presetId: presetId);
  }

  /// Начинает разбор жалобы. Изменения не выполняются.
  static Future<Map<String, dynamic>> start(String complaint) async {
    return _decode(await bind.aiStart(complaint: complaint));
  }

  /// Передаёт результаты проверок, выполненных на управляемой машине.
  static Future<Map<String, dynamic>> acceptFindings(
      List<Map<String, dynamic>> responses) async {
    return _decode(await bind.aiAcceptFindings(
        responsesJson: jsonEncode(responses)));
  }

  /// Готовит изменение: либо запрос к управляемой машине, либо просьба о
  /// подтверждении, которую нужно показать пользователю.
  static Future<Map<String, dynamic>> prepareRepair(String tool,
      {bool approved = false}) async {
    return _decode(
        await bind.aiPrepareRepair(tool: tool, approved: approved));
  }

  /// Сообщает итог починки, выполненной на управляемой машине.
  static Future<Map<String, dynamic>> acceptRepair(
      Map<String, dynamic> response) async {
    return _decode(
        await bind.aiAcceptRepair(responseJson: jsonEncode(response)));
  }

  /// Подсказки проверенных ранее действий для текущей проблемы.
  static Future<List<Map<String, dynamic>>> suggestions() async {
    final raw = await bind.aiSuggestions();
    if (raw.isEmpty) return [];
    final value = jsonDecode(raw);
    if (value is! List) return [];
    return value.cast<Map<String, dynamic>>();
  }

  /// Завершает разбор.
  static Future<void> reset() async {
    await bind.aiReset();
  }

  /// Инструменты, доступные в режиме.
  static Future<List<Map<String, dynamic>>> tools(String mode) async {
    final raw = await bind.aiTools(mode: mode);
    if (raw.isEmpty) return [];
    final value = jsonDecode(raw);
    if (value is! List) return [];
    return value.cast<Map<String, dynamic>>();
  }

  /// Включает или выключает голосовой ввод.
  static Future<Map<String, dynamic>> voiceEnable(bool enabled) async {
    return _decode(await bind.aiVoiceEnable(enabled: enabled));
  }

  /// Начинает запись голоса.
  static Future<Map<String, dynamic>> voiceStart() async {
    return _decode(await bind.aiVoiceStart());
  }

  /// Останавливает запись и переходит к распознаванию.
  static Future<Map<String, dynamic>> voiceStop() async {
    return _decode(await bind.aiVoiceStop());
  }

  /// Принимает распознанный текст.
  ///
  /// Распознавание выполняет клиент; сюда приходит готовый текст, который
  /// идёт в тот же разбор жалобы, что и напечатанный.
  static Future<Map<String, dynamic>> voiceFinish(String text,
      {double confidence = 1.0}) async {
    return _decode(
        await bind.aiVoiceFinish(text: text, confidence: confidence));
  }

  /// Отмечает неудачу распознавания.
  static Future<Map<String, dynamic>> voiceFail() async {
    return _decode(await bind.aiVoiceFail());
  }

  /// Текущее состояние записи.
  static Future<Map<String, dynamic>> voiceState() async {
    return _decode(await bind.aiVoiceState());
  }

  /// Показывает, куда пойдёт запись голоса.
  static Future<String> voiceNotice() async {
    return await bind.aiVoiceNotice();
  }

  /// Разбирает ответ; при ошибке возвращает объект с описанием.
  static Map<String, dynamic> _decode(String raw) {
    if (raw.isEmpty) return {'error': 'Помощник недоступен в этой сборке'};
    try {
      final value = jsonDecode(raw);
      if (value is Map<String, dynamic>) return value;
      return {'error': 'Неожиданный ответ помощника'};
    } catch (e) {
      return {'error': 'Не удалось разобрать ответ: $e'};
    }
  }
}
