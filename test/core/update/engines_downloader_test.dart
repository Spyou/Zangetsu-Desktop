import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:archive/archive.dart';
import 'package:crypto/crypto.dart';
import 'package:dio/dio.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:path/path.dart' as p;
import 'package:watch_app/core/update/engines_downloader.dart';
import 'package:watch_app/core/update/update_service.dart';
import 'package:watch_app/core/update/windows_updater.dart';

/// One GitHub asset as the API lists it.
Map<String, dynamic> _asset(
  String name, {
  int size = 100,
  String? digest = 'sha256:ABCDEF',
}) => {
  'name': name,
  'browser_download_url': 'https://example.com/$name',
  'size': size,
  'digest': ?digest,
};

/// One GitHub release as the API lists it.
Map<String, dynamic> _release(
  String tag,
  List<Map<String, dynamic>> assets, {
  bool draft = false,
}) => {'tag_name': tag, 'draft': draft, 'prerelease': true, 'assets': assets};

/// The files a complete engines zip carries (tiny stand-ins).
const _completeZip = {
  'extension-engine/miwayomi-all.jar': 'jar',
  'extension-engine/runtime/bin/javaw.exe': 'java',
  'extension-engine/runtime/lib/modules': 'modules',
  'engines/ffmpeg/ffmpeg.exe': 'ffmpeg',
  'engines/ffmpeg/ffprobe.exe': 'ffprobe',
};

/// Builds a zip holding [files] (name -> text).
Uint8List _zip(Map<String, String> files) {
  final archive = Archive();
  for (final e in files.entries) {
    archive.addFile(ArchiveFile.bytes(e.key, utf8.encode(e.value)));
  }
  return ZipEncoder().encodeBytes(archive);
}

/// Answers GitHub's release list without the network.
class _FakeService extends UpdateService {
  _FakeService(this.releases);
  final List<dynamic> releases;
  @override
  Future<T?> getFirst<T>(List<String> urls) async => releases as T;
}

/// Serves [bytes] for every download without the network.
class _BytesAdapter implements HttpClientAdapter {
  _BytesAdapter(this.bytes);
  final Uint8List bytes;

  @override
  Future<ResponseBody> fetch(
    RequestOptions options,
    Stream<Uint8List>? requestStream,
    Future<void>? cancelFuture,
  ) async => ResponseBody.fromBytes(
    bytes,
    200,
    headers: {
      Headers.contentLengthHeader: ['${bytes.length}'],
    },
  );

  @override
  void close({bool force = false}) {}
}

void main() {
  group('engines asset name', () {
    test('accepts Zangetsu-engines.zip with an optional suffix', () {
      for (final ok in [
        'Zangetsu-engines.zip',
        'zangetsu-ENGINES.ZIP',
        'Zangetsu-engines-v2.3.7-beta4.zip',
      ]) {
        expect(EnginesDownloader.isEnginesAssetName(ok), isTrue, reason: ok);
      }
    });

    test('rejects the app files and look-alikes', () {
      for (final bad in [
        'Zangetsu-PC-beta4.zip',
        'Zangetsu-PC-beta4-setup.exe',
        'Zangetsu-engines.zip.sha256',
        'Zangetsu-engines.7z',
        'Zangetsu-PC-engines.zip',
        'engines.zip',
      ]) {
        expect(EnginesDownloader.isEnginesAssetName(bad), isFalse, reason: bad);
      }
    });

    test('the app updater never picks the engines zip', () {
      final asset = WindowsUpdater.pickAsset([
        _asset('Zangetsu-engines.zip'),
        _asset('Zangetsu-PC-beta4.zip'),
      ], installed: false);
      expect(asset?.name, 'Zangetsu-PC-beta4.zip');
    });
  });

  group('pickEnginesAsset', () {
    test('picks the engines zip and reads its size and SHA-256', () {
      final asset = EnginesDownloader.pickEnginesAsset([
        _asset('Zangetsu-PC-beta4-setup.exe'),
        _asset('Zangetsu-engines.zip', size: 4242),
      ]);
      expect(asset?.name, 'Zangetsu-engines.zip');
      expect(asset?.size, 4242);
      expect(asset?.sha256, 'abcdef');
    });

    test('no digest means no hash; no address means no asset', () {
      expect(
        EnginesDownloader.pickEnginesAsset([
          _asset('Zangetsu-engines.zip', digest: null),
        ])?.sha256,
        isNull,
      );
      expect(
        EnginesDownloader.pickEnginesAsset([
          {'name': 'Zangetsu-engines.zip', 'browser_download_url': ''},
        ]),
        isNull,
      );
    });
  });

  group('pickEnginesRelease', () {
    final engines = [_asset('Zangetsu-engines.zip')];
    final appOnly = [_asset('Zangetsu-PC-x.zip')];

    test('prefers the newest release up to this build', () {
      final r = EnginesDownloader.pickEnginesRelease([
        _release('v2.3.7-beta5', engines),
        _release('v2.3.7-beta3', engines),
        _release('v2.3.7-beta2', engines),
        _release('v2.3.7-beta4', appOnly),
      ], 'v2.3.7-beta4');
      expect(r?.tag, 'v2.3.7-beta3');
    });

    test('falls back to the newest newer release', () {
      final r = EnginesDownloader.pickEnginesRelease([
        _release('v2.3.7-beta5', engines),
        _release('v2.3.7-beta6', engines),
        _release('v2.3.7-beta2', appOnly),
      ], 'v2.3.7-beta3');
      expect(r?.tag, 'v2.3.7-beta6');
    });

    test('skips drafts; nothing found gives null', () {
      expect(
        EnginesDownloader.pickEnginesRelease([
          _release('v2.3.7-beta3', engines, draft: true),
          _release('v2.3.7-beta2', appOnly),
        ], 'v2.3.7-beta3'),
        isNull,
      );
    });
  });

  group('unpackTarget', () {
    final out = p.join(Directory.systemTemp.path, 'engine-pack.new');

    test('keeps normal entries inside the folder', () {
      expect(
        EnginesDownloader.unpackTarget(out, 'engines/ffmpeg/ffmpeg.exe'),
        p.join(out, 'engines', 'ffmpeg', 'ffmpeg.exe'),
      );
      expect(
        EnginesDownloader.unpackTarget(out, r'extension-engine\x.jar'),
        p.join(out, 'extension-engine', 'x.jar'),
      );
    });

    test('refuses names that would land outside it', () {
      for (final bad in [
        '../evil.exe',
        'extension-engine/../../evil.exe',
        '/evil.exe',
        r'C:\Windows\evil.exe',
        'C:evil.exe',
        '',
      ]) {
        expect(EnginesDownloader.unpackTarget(out, bad), isNull, reason: bad);
      }
    });
  });

  group('folders', () {
    test('download, staging and old copies sit next to the install folder', () {
      const root = r'C:\Users\me\AppData\Local\com.spyou\Zangetsu\engine-pack';
      expect(EnginesDownloader.downloadDirFor(root), '$root.download');
      expect(EnginesDownloader.stagingDirFor(root), '$root.new');
      expect(EnginesDownloader.oldDirFor(root), '$root.old');
    });
  });

  group('install', () {
    late Directory temp;
    late String root;

    setUp(() {
      temp = Directory.systemTemp.createTempSync('engines-install-');
      root = p.join(temp.path, 'engine-pack');
    });
    tearDown(() async {
      // The old copy is removed in the background; give it a moment.
      await Future<void>.delayed(const Duration(milliseconds: 50));
      try {
        temp.deleteSync(recursive: true);
      } catch (_) {}
    });

    Future<String> writeZip(Map<String, String> files) async {
      final file = File(p.join(temp.path, 'Zangetsu-engines.zip'));
      await file.writeAsBytes(_zip(files));
      return file.path;
    }

    test(
      'unpacks into the install folder; unsafe entries are skipped',
      () async {
        final zip = await writeZip({..._completeZip, '../evil.txt': 'no'});
        await EnginesDownloader.installZip(zip, root);
        expect(
          File(
            p.join(root, 'extension-engine', 'miwayomi-all.jar'),
          ).existsSync(),
          isTrue,
        );
        expect(
          File(
            p.join(root, 'extension-engine', 'runtime', 'bin', 'javaw.exe'),
          ).existsSync(),
          isTrue,
        );
        expect(
          File(
            p.join(root, 'engines', 'ffmpeg', 'ffprobe.exe'),
          ).readAsStringSync(),
          'ffprobe',
        );
        expect(File(p.join(temp.path, 'evil.txt')).existsSync(), isFalse);
        expect(EnginesDownloader.missingFiles(root), isEmpty);
        expect(
          Directory(EnginesDownloader.stagingDirFor(root)).existsSync(),
          isFalse,
        );
      },
    );

    test(
      'a new copy replaces the old one after stopping the engines',
      () async {
        await EnginesDownloader.installZip(await writeZip(_completeZip), root);
        File(p.join(root, 'stale.txt')).writeAsStringSync('old');
        var stopped = 0;
        await EnginesDownloader.installZip(
          await writeZip({..._completeZip, 'engines/ffmpeg/ffmpeg.exe': 'new'}),
          root,
          stopEngines: () async => stopped++,
        );
        expect(stopped, 1);
        expect(File(p.join(root, 'stale.txt')).existsSync(), isFalse);
        expect(
          File(
            p.join(root, 'engines', 'ffmpeg', 'ffmpeg.exe'),
          ).readAsStringSync(),
          'new',
        );
      },
    );

    test('an incomplete zip fails and keeps the installed copy', () async {
      await EnginesDownloader.installZip(await writeZip(_completeZip), root);
      final partial = Map.of(_completeZip)
        ..remove('extension-engine/runtime/bin/javaw.exe');
      await expectLater(
        EnginesDownloader.installZip(await writeZip(partial), root),
        throwsA(predicate((e) => '$e'.contains('missing files'))),
      );
      expect(EnginesDownloader.missingFiles(root), isEmpty);
    });

    test('checkDownload rejects a wrong size or hash', () async {
      final file = File(p.join(temp.path, 'z.zip'))
        ..writeAsBytesSync([1, 2, 3]);
      final hash = sha256.convert([1, 2, 3]).toString();
      await EnginesDownloader.checkDownload(
        file,
        WindowsUpdateAsset(name: 'z', url: '', size: 3, sha256: hash),
      );
      await expectLater(
        EnginesDownloader.checkDownload(
          file,
          const WindowsUpdateAsset(name: 'z', url: '', size: 4),
        ),
        throwsA(predicate((e) => '$e'.contains('incomplete'))),
      );
      await expectLater(
        EnginesDownloader.checkDownload(
          file,
          const WindowsUpdateAsset(name: 'z', url: '', size: 3, sha256: 'ab'),
        ),
        throwsA(predicate((e) => '$e'.contains("didn't match"))),
      );
    });

    test(
      'download and install from a release, then start the engines',
      () async {
        final bytes = _zip(_completeZip);
        final digest = sha256.convert(bytes).toString();
        var started = 0;
        final downloader = EnginesDownloader(
          dio: Dio()..httpClientAdapter = _BytesAdapter(bytes),
          service: _FakeService([
            _release('v2.3.7-beta3', [
              _asset(
                'Zangetsu-engines.zip',
                size: bytes.length,
                digest: 'sha256:$digest',
              ),
            ]),
          ]),
          currentTag: 'v2.3.7-beta3',
          installRoot: () => root,
          stopEngines: () async {},
          afterInstall: () async => started++,
        );
        final phases = <EnginesPhase>[];
        downloader.state.addListener(
          () => phases.add(downloader.state.value.phase),
        );

        expect(await downloader.downloadAndInstall(), isTrue);
        expect(started, 1);
        expect(downloader.state.value.phase, EnginesPhase.idle);
        expect(downloader.state.value.size, bytes.length);
        expect(
          phases,
          containsAllInOrder([
            EnginesPhase.checking,
            EnginesPhase.downloading,
            EnginesPhase.installing,
            EnginesPhase.idle,
          ]),
        );
        expect(EnginesDownloader.missingFiles(root), isEmpty);
        expect(downloader.installInfo()?.tag, 'v2.3.7-beta3');
        // The downloaded zip is cleaned up afterwards.
        await Future<void>.delayed(const Duration(milliseconds: 50));
        expect(
          Directory(EnginesDownloader.downloadDirFor(root)).existsSync(),
          isFalse,
        );
      },
    );

    test('no engines zip on GitHub fails with a readable reason', () async {
      final downloader = EnginesDownloader(
        service: _FakeService([
          _release('v2.3.7-beta3', [_asset('Zangetsu-PC-x.zip')]),
        ]),
        currentTag: 'v2.3.7-beta3',
        installRoot: () => root,
        afterInstall: () async {},
      );
      expect(await downloader.downloadAndInstall(), isFalse);
      expect(downloader.state.value.phase, EnginesPhase.failed);
      expect(downloader.state.value.error, contains("isn't on GitHub"));
    });
  });
}
