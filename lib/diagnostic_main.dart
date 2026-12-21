import 'dart:io';
import 'dart:convert';
import 'package:flutter/material.dart';
import 'package:file_picker/file_picker.dart';
import 'package:path_provider/path_provider.dart';
import 'package:GitSync/src/rust/api/git_manager.dart' as GitManagerRs;
import 'package:GitSync/src/rust/frb_generated.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await RustLib.init();
  final home = await getApplicationDocumentsDirectory();
  GitManagerRs.init(homepath: home.path);
  runApp(const DiagnosticApp());
}

class DiagnosticApp extends StatelessWidget {
  const DiagnosticApp({super.key});
  @override
  Widget build(BuildContext context) => MaterialApp(
    title: 'GitSync diagnostics',
    theme: ThemeData(colorSchemeSeed: Colors.blue, useMaterial3: true),
    home: const DiagnosticPage(),
  );
}

class DiagnosticPage extends StatefulWidget {
  const DiagnosticPage({super.key});
  @override
  State<DiagnosticPage> createState() => _DiagnosticPageState();
}

class _DiagnosticPageState extends State<DiagnosticPage> {
  final _url = TextEditingController();
  final _clonePath = TextEditingController();
  final _logPath = TextEditingController();
  final _events = <String>[];
  bool _running = false;
  String _status = 'Ready';

  void _log(String message) {
    final line = '\${DateTime.now().toIso8601String()} $message';
    _events.add(line);
    debugPrint('[GITSYNC_DIAG] $line');
    if (mounted) setState(() => _status = message);
  }

  Future<void> _chooseCloneDirectory() async {
    final path = await FilePicker.platform.getDirectoryPath(dialogTitle: 'Choose clone destination');
    if (path != null) _clonePath.text = path;
  }

  Future<void> _chooseLogFile() async {
    final path = await FilePicker.platform.saveFile(
      dialogTitle: 'Choose diagnostic log destination',
      fileName: 'gitsync-diagnostic.log',
      type: FileType.custom,
      allowedExtensions: ['log', 'txt'],
    );
    if (path != null) _logPath.text = path;
  }

  Future<void> _runClone() async {
    final url = _url.text.trim();
    final destination = _clonePath.text.trim();
    if (url.isEmpty || destination.isEmpty) {
      _log('Enter repository URL and clone destination');
      return;
    }
    setState(() => _running = true);
    _events.clear();
    final runId = DateTime.now().microsecondsSinceEpoch;
    _log('clone_start run_id=$runId url=$url destination=$destination');
    try {
      await Directory(destination).create(recursive: true);
      await GitManagerRs.cloneRepository(
        url: url,
        pathString: destination,
        provider: 'HTTPS',
        credentials: ('', ''),
        author: ('GitSync diagnostics', 'diagnostics@localhost'),
        depth: null,
        bare: false,
        cloneTaskCallback: (message) async => _log('sideband $message'),
        cloneProgressCallback: (progress) async => _log('progress=$progress'),
        log: (type, message) async => _log('\${type.name}: $message'),
      );
      _log('clone_end run_id=$runId result=success');
    } catch (error, stack) {
      _log('clone_end run_id=$runId result=error error=$error');
      _events.add(stack.toString());
    } finally {
      if (mounted) setState(() => _running = false);
    }
    await _saveLogs();
  }

  Future<void> _saveLogs() async {
    final buffer = StringBuffer()
      ..writeln('GitSync diagnostic capture')
      ..writeln('timestamp=\${DateTime.now().toIso8601String()}')
      ..writeln('package=com.viscouspot.gitsync.dev')
      ..writeln('repository=\${_url.text.trim()}')
      ..writeln('destination=\${_clonePath.text.trim()}')
      ..writeln('--- app events ---')
      ..writeln(_events.join('\n'))
      ..writeln('--- native logcat: GitSyncLibgit2 ---');
    try {
      final result = await Process.run('/system/bin/logcat', ['-d', '-v', 'threadtime', '-s', 'GitSyncLibgit2:E']);
      buffer.writeln(result.stdout);
      if (result.stderr.toString().isNotEmpty) buffer.writeln('logcat_stderr=\${result.stderr}');
    } catch (error) {
      buffer.writeln('logcat_capture_error=$error');
    }
    final bytes = utf8.encode(buffer.toString());
    final requestedPath = _logPath.text.trim();
    if (requestedPath.isNotEmpty && !requestedPath.startsWith('content://')) {
      try {
        await File(requestedPath).writeAsBytes(bytes, flush: true);
        _log('logs_saved path=$requestedPath');
        return;
      } catch (error) {
        _log('direct_log_save_failed error=$error');
      }
    }
    final saved = await FilePicker.platform.saveFile(
      dialogTitle: 'Save diagnostic logs',
      fileName: 'gitsync-diagnostic-\${DateTime.now().millisecondsSinceEpoch}.log',
      type: FileType.custom,
      allowedExtensions: ['log', 'txt'],
      bytes: bytes,
    );
    _log(saved == null ? 'log_export_cancelled' : 'logs_exported');
  }

  @override
  void dispose() {
    _url.dispose();
    _clonePath.dispose();
    _logPath.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: const Text('GitSync diagnostics')),
    body: ListView(
      padding: const EdgeInsets.all(16),
      children: [
        const Text('Minimal clone reproducer. Use a public HTTPS repository or a test server that does not require credentials.'),
        const SizedBox(height: 16),
        TextField(controller: _url, decoration: const InputDecoration(labelText: 'Repository URL', border: OutlineInputBorder()), keyboardType: TextInputType.url),
        const SizedBox(height: 12),
        TextField(controller: _clonePath, decoration: const InputDecoration(labelText: 'Clone destination path', border: OutlineInputBorder())),
        Align(alignment: Alignment.centerLeft, child: TextButton.icon(onPressed: _running ? null : _chooseCloneDirectory, icon: const Icon(Icons.folder_open), label: const Text('Choose clone folder'))),
        const SizedBox(height: 8),
        TextField(controller: _logPath, decoration: const InputDecoration(labelText: 'Log file path (optional)', hintText: 'Choose a destination or leave empty for Save dialog', border: OutlineInputBorder())),
        Align(alignment: Alignment.centerLeft, child: TextButton.icon(onPressed: _running ? null : _chooseLogFile, icon: const Icon(Icons.save_alt), label: const Text('Choose log file'))),
        const SizedBox(height: 12),
        FilledButton.icon(
          onPressed: _running ? null : _runClone,
          icon: _running ? const SizedBox(width: 18, height: 18, child: CircularProgressIndicator(strokeWidth: 2)) : const Icon(Icons.play_arrow),
          label: Text(_running ? 'Cloning…' : 'Test clone and save logs'),
        ),
        const SizedBox(height: 16),
        SelectableText(_status),
      ],
    ),
  );
}
