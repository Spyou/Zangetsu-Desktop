import 'dart:ffi';
import 'dart:io';

/// A program the app started (or one of those started in turn).
class ChildProcess {
  const ChildProcess(this.pid, this.name, this.bytes);

  final int pid;

  /// File name without `.exe`, e.g. `javaw` or `msedgewebview2`.
  final String name;

  /// Private memory in bytes.
  final int bytes;
}

/// Finds everything below [root] in a `pid -> (parent, name)` table. Windows
/// reuses process ids, so the table can hold a loop; each id is taken once.
Map<int, String> descendantsOf(int root, Map<int, (int, String)> table) {
  final byParent = <int, List<int>>{};
  table.forEach((pid, row) => (byParent[row.$1] ??= []).add(pid));
  final found = <int, String>{};
  final queue = [root];
  while (queue.isNotEmpty) {
    for (final pid in byParent[queue.removeLast()] ?? const <int>[]) {
      if (pid == root || pid == 0 || found.containsKey(pid)) continue;
      found[pid] = table[pid]!.$2;
      queue.add(pid);
    }
  }
  return found;
}

/// Reads how much memory the app and the programs it started use, straight
/// from Windows. Private memory is used (what a program really holds) rather
/// than the working set, which Windows shrinks by itself for idle programs
/// and would hide a leak.
class DesktopProcessMemory {
  DesktopProcessMemory._(DynamicLibrary kernel32, DynamicLibrary ole32)
    : _memoryInfo = kernel32
          .lookupFunction<
            Int32 Function(Pointer<Void>, Pointer<Uint8>, Uint32),
            int Function(Pointer<Void>, Pointer<Uint8>, int)
          >('K32GetProcessMemoryInfo'),
      _currentProcess = kernel32
          .lookupFunction<Pointer<Void> Function(), Pointer<Void> Function()>(
            'GetCurrentProcess',
          ),
      _openProcess = kernel32
          .lookupFunction<
            Pointer<Void> Function(Uint32, Int32, Uint32),
            Pointer<Void> Function(int, int, int)
          >('OpenProcess'),
      _closeHandle = kernel32
          .lookupFunction<
            Int32 Function(Pointer<Void>),
            int Function(Pointer<Void>)
          >('CloseHandle'),
      _snapshot = kernel32
          .lookupFunction<
            Pointer<Void> Function(Uint32, Uint32),
            Pointer<Void> Function(int, int)
          >('CreateToolhelp32Snapshot'),
      _first = kernel32
          .lookupFunction<
            Int32 Function(Pointer<Void>, Pointer<Uint8>),
            int Function(Pointer<Void>, Pointer<Uint8>)
          >('Process32FirstW'),
      _next = kernel32
          .lookupFunction<
            Int32 Function(Pointer<Void>, Pointer<Uint8>),
            int Function(Pointer<Void>, Pointer<Uint8>)
          >('Process32NextW'),
      // One small buffer for the whole session, so measuring never allocates.
      _buffer = ole32
          .lookupFunction<
            Pointer<Uint8> Function(IntPtr),
            Pointer<Uint8> Function(int)
          >('CoTaskMemAlloc')(_entrySize);

  /// Null away from 64-bit Windows, or when a Windows call is missing.
  static final DesktopProcessMemory? instance = _open();

  static DesktopProcessMemory? _open() {
    if (!Platform.isWindows || sizeOf<IntPtr>() != 8) return null;
    try {
      final made = DesktopProcessMemory._(
        DynamicLibrary.open('kernel32.dll'),
        DynamicLibrary.open('ole32.dll'),
      );
      return made._buffer == nullptr ? null : made;
    } catch (_) {
      return null;
    }
  }

  // PROCESS_MEMORY_COUNTERS_EX, 64-bit.
  static const _countersSize = 80, _privateUsage = 72;
  // PROCESSENTRY32W, 64-bit.
  static const _entrySize = 568, _entryPid = 8, _entryParent = 32;
  static const _entryName = 44, _entryNameLength = 260;

  static const _queryLimitedInformation = 0x1000;
  static const _snapshotProcesses = 0x2;

  final int Function(Pointer<Void>, Pointer<Uint8>, int) _memoryInfo;
  final Pointer<Void> Function() _currentProcess;
  final Pointer<Void> Function(int, int, int) _openProcess;
  final int Function(Pointer<Void>) _closeHandle;
  final Pointer<Void> Function(int, int) _snapshot;
  final int Function(Pointer<Void>, Pointer<Uint8>) _first;
  final int Function(Pointer<Void>, Pointer<Uint8>) _next;
  final Pointer<Uint8> _buffer;

  /// The app's own private memory in bytes, or null when unreadable.
  int? self() => _private(_currentProcess());

  /// Every program the app started that is still running.
  List<ChildProcess> children() {
    final out = <ChildProcess>[];
    descendantsOf(pid, _processTable()).forEach((id, name) {
      final handle = _openProcess(_queryLimitedInformation, 0, id);
      if (handle == nullptr) return;
      try {
        final bytes = _private(handle);
        if (bytes != null) out.add(ChildProcess(id, name, bytes));
      } finally {
        _closeHandle(handle);
      }
    });
    return out;
  }

  int? _private(Pointer<Void> process) {
    _buffer.cast<Uint32>().value = _countersSize;
    if (_memoryInfo(process, _buffer, _countersSize) == 0) return null;
    return (_buffer + _privateUsage).cast<Uint64>().value;
  }

  Map<int, (int, String)> _processTable() {
    final table = <int, (int, String)>{};
    final snapshot = _snapshot(_snapshotProcesses, 0);
    if (snapshot == nullptr || snapshot.address == -1) return table;
    try {
      _buffer.cast<Uint32>().value = _entrySize;
      var more = _first(snapshot, _buffer);
      while (more != 0) {
        final id = (_buffer + _entryPid).cast<Uint32>().value;
        final parent = (_buffer + _entryParent).cast<Uint32>().value;
        table[id] = (parent, _name());
        more = _next(snapshot, _buffer);
      }
    } finally {
      _closeHandle(snapshot);
    }
    return table;
  }

  String _name() {
    final units = (_buffer + _entryName).cast<Uint16>();
    final chars = <int>[];
    for (var i = 0; i < _entryNameLength; i++) {
      final unit = (units + i).value;
      if (unit == 0) break;
      chars.add(unit);
    }
    final name = String.fromCharCodes(chars);
    return name.toLowerCase().endsWith('.exe')
        ? name.substring(0, name.length - 4)
        : name;
  }
}
