// Builds the core for `flutter run`, tests and packaged apps alike. Flutter bundles, signs and finds the library;
// lib/src/door_io.dart calls it. A browser's is built by web/build.mjs instead.
import 'dart:io';

import 'package:code_assets/code_assets.dart';
import 'package:hooks/hooks.dart';

Future<void> main(List<String> args) => build(args, (input, output) async {
  if (!input.config.buildCodeAssets) return;
  final code = input.config.code;
  final os = code.targetOS;
  final cpu = switch (code.targetArchitecture) {
    Architecture.arm64 => 'aarch64',
    Architecture.x64 => 'x86_64',
    Architecture.arm => 'armv7',
    _ => throw UnsupportedError('The core is not built for: ${code.targetArchitecture}'),
  };
  final target = switch (os) {
    OS.macOS => '$cpu-apple-darwin',
    OS.iOS when cpu == 'aarch64' && code.iOS.targetSdk == IOSSdk.iPhoneSimulator => 'aarch64-apple-ios-sim',
    OS.iOS => '$cpu-apple-ios',
    OS.windows => '$cpu-pc-windows-msvc',
    OS.linux => '$cpu-unknown-linux-gnu',
    OS.android when cpu == 'armv7' => 'armv7-linux-androideabi',
    OS.android => '$cpu-linux-android',
    _ => throw UnsupportedError('The core is not built for: $os'),
  };
  final crate = input.packageRoot.resolve('../');
  for (final file in ['Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml']) {
    output.dependencies.add(crate.resolve(file));
  }
  await for (final file in Directory.fromUri(crate.resolve('src/')).list(recursive: true)) {
    if (file is File && file.path.endsWith('.rs')) output.dependencies.add(file.uri);
  }
  // Flutter links only what it packs to ship. Tests and debug builds take the profile that builds quickly.
  final profile = input.config.linkingEnabled ? 'release' : 'quick';
  final out = input.outputDirectory.resolve('cargo/');
  final env = <String, String>{'CARGO_TARGET_DIR': out.toFilePath(), 'CARGO_PROFILE_RELEASE_STRIP': 'false'};
  final flags = <String>[];
  if (os == OS.android) {
    final cc = code.cCompiler!.compiler;
    final triple = cpu == 'armv7' ? 'armv7a-linux-androideabi' : target;
    final clang = cc.resolve('$triple${code.android.targetNdkApi}-clang${Platform.isWindows ? '.cmd' : ''}');
    env['CARGO_TARGET_${target.toUpperCase().replaceAll('-', '_')}_LINKER'] = clang.toFilePath();
    // SQLite's C is built with the same.
    final name = target.replaceAll('-', '_');
    env['CC_$name'] = clang.toFilePath();
    env['AR_$name'] = code.cCompiler!.archiver.toFilePath();
    flags.addAll(['-C', 'link-arg=-Wl,-z,max-page-size=16384', '-C', 'link-arg=-Wl,-soname,libuplink_core.so']);
  } else if (os == OS.iOS || os == OS.macOS) {
    final v = os == OS.iOS ? code.iOS.deploymentVersion : code.macOS.deploymentVersion;
    env[os == OS.iOS ? 'IPHONEOS_DEPLOYMENT_TARGET' : 'MACOSX_DEPLOYMENT_TARGET'] = '${v.major}.${v.minor}.${v.patch}';
    // Inside Xcode `cc` is the bare compiler, and SQLite's C then finds no stdio.h unless it is told where the SDK is.
    if (os == OS.macOS) {
      final sdk = await Process.run('xcrun', ['--sdk', 'macosx', '--show-sdk-path']);
      if (sdk.exitCode == 0) env['SDKROOT'] = '${sdk.stdout}'.trim();
    }
  }

  final proc = await Process.run(
    'cargo',
    ['rustc', '--quiet', '--profile', profile, '--locked', '--lib', '--target', target, '--', ...flags],
    workingDirectory: crate.toFilePath(),
    environment: env,
  );
  if (proc.exitCode != 0) {
    throw StateError('The core did not build for $target. It may need: rustup target add $target\n${proc.stderr}');
  }
  final library = os.dylibFileName('uplink_core');
  output.assets.code.add(
    CodeAsset(
      package: input.packageName,
      name: 'src/door_io.dart',
      file: out.resolve('$target/$profile/$library'),
      linkMode: DynamicLoadingBundled(),
    ),
  );
});
