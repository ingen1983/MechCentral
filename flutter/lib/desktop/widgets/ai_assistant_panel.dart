import 'dart:async';

import 'package:flutter/material.dart';

import '../../models/ai_model.dart';

/// Панель ИИ-помощника в окне сессии.
///
/// Пользователь описывает проблему словами или голосом, помощник собирает
/// диагностику на его компьютере и предлагает починку. Значимые изменения
/// выполняются только после подтверждения — панель показывает, что именно
/// будет сделано и как это отменить.
///
/// Панель не показывается, если помощник выключен в сборке: тогда
/// [AiBridge.isAvailable] возвращает false.
class AiAssistantPanel extends StatefulWidget {
  /// Список инструментов текущего набора: закрепляет панель у правого края
  /// окна сессии.
  const AiAssistantPanel({Key? key}) : super(key: key);

  @override
  State<AiAssistantPanel> createState() => _AiAssistantPanelState();
}

/// Состояние разбора: что показывать пользователю.
enum _Stage { idle, planning, review, working, done }

class _AiAssistantPanelState extends State<AiAssistantPanel> {
  final _complaint = TextEditingController();
  final _scroll = ScrollController();

  /// Поле ввода ключа доступа. Ключ не показывается открытым текстом.
  final _key = TextEditingController();

  _Stage _stage = _Stage.idle;
  String _scenario = '';
  String _message = '';
  String? _error;

  /// Найденные проверки: имя инструмента и результат.
  List<Map<String, dynamic>> _findings = [];

  /// Предложение починки, ожидающее решения пользователя.
  Map<String, dynamic>? _proposal;

  /// Проверенные ранее действия для этой проблемы.
  List<Map<String, dynamic>> _suggestions = [];

  bool _voiceEnabled = false;
  bool _recording = false;
  bool _busy = false;

  /// Открыта ли настройка сервиса: выбор поставщика и ввод ключа.
  bool _setupOpen = false;

  /// Доступные сервисы: идентификатор, название, нужен ли ключ, задан ли он.
  List<Map<String, dynamic>> _providers = [];

  /// Выбранный сервис.
  String _providerId = '';

  /// Куда уйдут данные для выбранного сервиса.
  String _ownershipNotice = '';

  /// Какие ключи уже заданы (без раскрытия самих ключей).
  String _keysSummary = '';

  @override
  void initState() {
    super.initState();
    _loadStatus();
  }

  @override
  void dispose() {
    _complaint.dispose();
    _key.dispose();
    _scroll.dispose();
    super.dispose();
  }

  Future<void> _loadStatus() async {
    final status = await AiBridge.status();
    if (!mounted) return;
    setState(() {
      _voiceEnabled = status['voice'] == true;
    });
  }

  /// Запускает разбор жалобы.
  Future<void> _start() async {
    final complaint = _complaint.text.trim();
    if (complaint.isEmpty) return;
    setState(() {
      _busy = true;
      _stage = _Stage.planning;
      _error = null;
      _findings = [];
      _proposal = null;
      _suggestions = [];
    });
    try {
      final result = await AiBridge.start(complaint);
      if (!mounted) return;
      if (result['kind'] == 'clarify') {
        setState(() {
          _busy = false;
          _stage = _Stage.idle;
          _message = (result['question'] ?? '').toString();
        });
        return;
      }
      if (result['kind'] != 'planned') {
        setState(() {
          _busy = false;
          _stage = _Stage.idle;
          _error = (result['detail'] ?? result['error'] ?? 'Не удалось начать разбор')
              .toString();
        });
        return;
      }
      setState(() {
        _scenario = (result['scenario'] ?? '').toString();
        _message = 'Проблема: $_scenario';
      });
      // Диагностика выполняется на управляемой машине; её результаты
      // передаются в acceptFindings. Здесь показывается переход к проверке.
      await _loadSuggestions();
      if (mounted) {
        setState(() {
          _busy = false;
          _stage = _Stage.review;
        });
      }
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _stage = _Stage.idle;
        _error = e.toString();
      });
    }
  }

  Future<void> _loadSuggestions() async {
    final list = await AiBridge.suggestions();
    if (!mounted) return;
    setState(() => _suggestions = list);
  }

  /// Открывает или закрывает настройку сервиса.
  Future<void> _toggleSetup() async {
    final open = !_setupOpen;
    setState(() => _setupOpen = open);
    if (open) await _loadProviders();
  }

  /// Загружает список сервисов и сведения о заданных ключах.
  Future<void> _loadProviders() async {
    final list = await AiBridge.providers();
    final overview = await AiBridge.keysOverview();
    if (!mounted) return;
    setState(() {
      _providers = list;
      final configured = overview['configured'];
      _keysSummary = configured is List ? configured.join(', ') : '';
      if (_providerId.isEmpty && list.isNotEmpty) {
        _providerId = (list.first['id'] ?? '').toString();
      }
    });
    if (_providerId.isNotEmpty) await _loadNotice(_providerId);
  }

  /// Загружает предупреждение о том, куда уйдут данные.
  Future<void> _loadNotice(String presetId) async {
    final notice = await AiBridge.ownershipNotice(presetId);
    if (!mounted) return;
    setState(() => _ownershipNotice = notice);
  }

  /// Сохраняет ключ выбранного сервиса.
  Future<void> _saveKey() async {
    final key = _key.text.trim();
    if (key.isEmpty || _providerId.isEmpty) return;
    setState(() => _busy = true);
    final result = await AiBridge.setKey(_providerId, key);
    if (!mounted) return;
    setState(() {
      _busy = false;
      if (result['ok'] == true) {
        _key.clear();
        _message = 'Ключ сохранён: ${result['masked'] ?? ''}';
        _error = null;
      } else {
        _error = (result['error'] ?? 'Ключ не принят').toString();
      }
    });
    await _loadProviders();
  }

  /// Удаляет ключ выбранного сервиса.
  Future<void> _removeKey() async {
    if (_providerId.isEmpty) return;
    setState(() => _busy = true);
    await AiBridge.removeKey(_providerId);
    if (!mounted) return;
    setState(() {
      _busy = false;
      _message = 'Ключ удалён.';
      _error = null;
    });
    await _loadProviders();
  }

  /// Показывает, что будет сделано, и просит подтверждение.
  Future<void> _propose(String tool) async {
    setState(() => _busy = true);
    final result = await AiBridge.prepareRepair(tool, approved: false);
    if (!mounted) return;
    setState(() {
      _busy = false;
      if (result['kind'] == 'confirm') {
        _proposal = result;
      } else if (result['kind'] == 'request') {
        // Действие безопасно, но выполняется на управляемой машине: панель
        // показывает запрос для отправки.
        _proposal = {
          'tool': result['tool'],
          'command': 'безопасное действие',
          'approved': true,
          'payload': result['payload'],
        };
      } else {
        _error = (result['error'] ?? 'Действие недоступно').toString();
      }
    });
  }

  /// Подтверждает и выполняет изменение.
  Future<void> _confirm() async {
    final proposal = _proposal;
    if (proposal == null) return;
    setState(() {
      _busy = true;
      _stage = _Stage.working;
    });
    final tool = (proposal['tool'] ?? '').toString();
    final result = await AiBridge.prepareRepair(tool, approved: true);
    if (!mounted) return;
    if (result['kind'] == 'request') {
      // Запрос готов к отправке на управляемую машину.
      setState(() {
        _busy = false;
        _proposal = null;
        _stage = _Stage.done;
        _message = 'Действие отправлено на выполнение.';
      });
    } else {
      setState(() {
        _busy = false;
        _stage = _Stage.review;
        _error = (result['error'] ?? result['detail'] ?? 'Не удалось выполнить')
            .toString();
      });
    }
  }

  /// Отклоняет предложение.
  void _decline() {
    setState(() {
      _proposal = null;
      _message = 'Действие отменено.';
    });
  }

  /// Переключает запись голоса.
  Future<void> _toggleVoice() async {
    if (!_voiceEnabled) {
      final enabled = await AiBridge.voiceEnable(true);
      if (!mounted || enabled['ok'] != true) return;
      setState(() => _voiceEnabled = true);
    }
    if (_recording) {
      await AiBridge.voiceStop();
      if (!mounted) return;
      setState(() => _recording = false);
      // Распознавание выполняет клиент; здесь принимается готовый текст.
      // Пока текст не пришёл, панель не показывает результат.
      return;
    }
    final started = await AiBridge.voiceStart();
    if (!mounted) return;
    setState(() => _recording = started['ok'] == true);
  }

  @override
  Widget build(BuildContext context) {
    return Container(
      width: 340,
      color: Theme.of(context).colorScheme.surface,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _header(context),
          const Divider(height: 1),
          Expanded(
            child: ListView(
              controller: _scroll,
              padding: const EdgeInsets.all(12),
              children: [
                if (_setupOpen) _setupBox(context),
                if (_error != null) _errorBox(context, _error!),
                if (_message.isNotEmpty && _error == null) _infoBox(context, _message),
                if (_proposal != null) _proposalBox(context, _proposal!),
                if (_suggestions.isNotEmpty) _suggestionsBox(context),
                if (_findings.isNotEmpty) _findingsBox(context),
              ],
            ),
          ),
          const Divider(height: 1),
          _inputRow(context),
        ],
      ),
    );
  }

  Widget _header(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      child: Row(
        children: [
          const Icon(Icons.build_circle_outlined, size: 20),
          const SizedBox(width: 8),
          Expanded(
            child: Text(
              _stage == _Stage.idle ? 'Помощник' : 'Помощник: $_scenario',
              style: Theme.of(context).textTheme.titleSmall,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          if (_busy)
            const SizedBox(
              width: 16,
              height: 16,
              child: CircularProgressIndicator(strokeWidth: 2),
            ),
          IconButton(
            tooltip: 'Настройка модели и ключа',
            iconSize: 18,
            onPressed: _busy ? null : _toggleSetup,
            icon: Icon(_setupOpen ? Icons.settings : Icons.settings_outlined),
          ),
        ],
      ),
    );
  }

  /// Настройка модели: выбор сервиса и ключ доступа пользователя.
  ///
  /// Ключ вводит сам пользователь, и он остаётся на его компьютере. Для внешних
  /// сервисов показывается, куда уйдут данные: выбор сервиса и ответственность
  /// за него остаются за пользователем.
  Widget _setupBox(BuildContext context) {
    final theme = Theme.of(context);
    final selected = _providers.firstWhere(
      (p) => (p['id'] ?? '').toString() == _providerId,
      orElse: () => const <String, dynamic>{},
    );
    final needsKey = selected['needsKey'] == true;
    final configured = selected['configured'] == true;
    final isLocal = selected['local'] == true;

    return Card(
      color: theme.colorScheme.surfaceContainerHighest,
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text('Модель и ключ', style: theme.textTheme.labelLarge),
            const SizedBox(height: 8),
            if (_providers.isEmpty)
              const Text('Список сервисов недоступен.', style: TextStyle(fontSize: 12))
            else
              DropdownButtonFormField<String>(
                value: _providerId.isEmpty ? null : _providerId,
                isDense: true,
                decoration: const InputDecoration(
                  labelText: 'Сервис',
                  isDense: true,
                  border: OutlineInputBorder(),
                ),
                items: _providers
                    .map((p) => DropdownMenuItem<String>(
                          value: (p['id'] ?? '').toString(),
                          child: Text(
                            (p['title'] ?? '').toString(),
                            style: const TextStyle(fontSize: 12),
                            overflow: TextOverflow.ellipsis,
                          ),
                        ))
                    .toList(),
                onChanged: _busy
                    ? null
                    : (value) {
                        if (value == null) return;
                        setState(() => _providerId = value);
                        _loadNotice(value);
                      },
              ),
            if (selected['model'] != null) ...[
              const SizedBox(height: 6),
              Text('Модель по умолчанию: ${selected['model']}',
                  style: const TextStyle(fontSize: 11)),
            ],
            if (needsKey) ...[
              const SizedBox(height: 10),
              TextField(
                controller: _key,
                enabled: !_busy,
                obscureText: true,
                decoration: InputDecoration(
                  labelText: configured ? 'Ключ задан — заменить' : 'Ключ доступа',
                  isDense: true,
                  border: const OutlineInputBorder(),
                  helperText: 'Ключ остаётся на этом компьютере',
                  helperStyle: const TextStyle(fontSize: 10),
                ),
                onSubmitted: (_) => _saveKey(),
              ),
              const SizedBox(height: 8),
              Row(
                children: [
                  FilledButton(
                    onPressed: _busy || _key.text.trim().isEmpty ? null : _saveKey,
                    child: const Text('Сохранить'),
                  ),
                  const SizedBox(width: 6),
                  if (configured)
                    TextButton(
                      onPressed: _busy ? null : _removeKey,
                      child: const Text('Удалить'),
                    ),
                ],
              ),
            ] else ...[
              const SizedBox(height: 8),
              const Text('Ключ не требуется: модель работает на этом компьютере.',
                  style: TextStyle(fontSize: 11)),
            ],
            if (!isLocal && _ownershipNotice.isNotEmpty) ...[
              const SizedBox(height: 10),
              Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Icon(Icons.info_outline, size: 14, color: theme.colorScheme.primary),
                  const SizedBox(width: 6),
                  Expanded(
                    child: Text(_ownershipNotice, style: const TextStyle(fontSize: 11)),
                  ),
                ],
              ),
            ],
            if (_keysSummary.isNotEmpty) ...[
              const SizedBox(height: 8),
              Text('Ключи заданы: $_keysSummary', style: const TextStyle(fontSize: 11)),
            ],
          ],
        ),
      ),
    );
  }

  Widget _errorBox(BuildContext context, String text) {
    return Card(
      color: Theme.of(context).colorScheme.errorContainer,
      child: Padding(
        padding: const EdgeInsets.all(10),
        child: Text(text, style: const TextStyle(fontSize: 13)),
      ),
    );
  }

  Widget _infoBox(BuildContext context, String text) {
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(10),
        child: Text(text, style: const TextStyle(fontSize: 13)),
      ),
    );
  }

  /// Предложение починки: что будет сделано и как отменить.
  Widget _proposalBox(BuildContext context, Map<String, dynamic> proposal) {
    final command = (proposal['command'] ?? '').toString();
    final undo = proposal['undo'];
    return Card(
      color: Theme.of(context).colorScheme.primaryContainer,
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text('Предлагается выполнить',
                style: Theme.of(context).textTheme.labelLarge),
            const SizedBox(height: 6),
            Text(command, style: const TextStyle(fontSize: 12)),
            if (undo != null) ...[
              const SizedBox(height: 8),
              Row(
                children: [
                  const Icon(Icons.undo, size: 14),
                  const SizedBox(width: 6),
                  Expanded(
                    child: Text('Откат: $undo',
                        style: const TextStyle(fontSize: 11)),
                  ),
                ],
              ),
            ],
            const SizedBox(height: 10),
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: [
                TextButton(onPressed: _busy ? null : _decline, child: const Text('Отмена')),
                const SizedBox(width: 6),
                FilledButton(
                  onPressed: _busy ? null : _confirm,
                  child: const Text('Выполнить'),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }

  /// Проверенные ранее действия: их предлагают первыми.
  Widget _suggestionsBox(BuildContext context) {
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(10),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text('Ранее помогало',
                style: Theme.of(context).textTheme.labelLarge),
            const SizedBox(height: 6),
            ..._suggestions.take(5).map((s) {
              final tool = (s['tool'] ?? '').toString();
              final helped = s['helped'] ?? 0;
              return ListTile(
                dense: true,
                contentPadding: EdgeInsets.zero,
                title: Text(tool, style: const TextStyle(fontSize: 12)),
                subtitle: Text('помогло: $helped',
                    style: const TextStyle(fontSize: 11)),
                trailing: TextButton(
                  onPressed: _busy ? null : () => _propose(tool),
                  child: const Text('Применить'),
                ),
              );
            }),
          ],
        ),
      ),
    );
  }

  /// Результаты проверок на управляемой машине.
  Widget _findingsBox(BuildContext context) {
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(10),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text('Результаты проверок',
                style: Theme.of(context).textTheme.labelLarge),
            const SizedBox(height: 6),
            ..._findings.map((f) {
              final ok = f['success'] == true;
              return Padding(
                padding: const EdgeInsets.symmetric(vertical: 3),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Icon(ok ? Icons.check_circle_outline : Icons.error_outline,
                        size: 14,
                        color: ok ? Colors.green : Theme.of(context).colorScheme.error),
                    const SizedBox(width: 6),
                    Expanded(
                      child: Text((f['tool'] ?? '').toString(),
                          style: const TextStyle(fontSize: 12)),
                    ),
                  ],
                ),
              );
            }),
          ],
        ),
      ),
    );
  }

  /// Поле ввода жалобы и кнопка записи голоса.
  Widget _inputRow(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.all(10),
      child: Row(
        children: [
          Expanded(
            child: TextField(
              controller: _complaint,
              enabled: !_busy,
              decoration: const InputDecoration(
                hintText: 'Что не работает?',
                isDense: true,
                border: OutlineInputBorder(),
              ),
              onSubmitted: (_) => _start(),
              maxLines: 2,
              minLines: 1,
            ),
          ),
          const SizedBox(width: 6),
          IconButton(
            tooltip: _recording ? 'Остановить запись' : 'Сказать голосом',
            onPressed: _busy ? null : _toggleVoice,
            icon: Icon(_recording ? Icons.mic : Icons.mic_none,
                color: _recording ? Colors.red : null),
          ),
          IconButton(
            tooltip: 'Начать разбор',
            onPressed: _busy ? null : _start,
            icon: const Icon(Icons.send),
          ),
        ],
      ),
    );
  }
}
