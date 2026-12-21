import { spawnSync } from 'node:child_process';
import { copyFileSync, cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const project = join(root, 'mobile/ios');
const derivedData = join(project, '.build/app');
const artifacts = join(root, 'mobile/.artifacts');
const { version } = JSON.parse(readFileSync(join(root, 'package.json'), 'utf8'));

if (process.platform !== 'darwin') throw new Error('iOS 构建需要 macOS 和完整 Xcode。');
if (process.argv.length !== 2) throw new Error('此入口构建 iPhone/iPad 通用未签名真机包，不接受额外参数。');

function run(command, args, cwd = root) {
  const result = spawnSync(command, args, { cwd, stdio: 'inherit' });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${command} 构建失败 (${result.status})。`);
}

run('xcodegen', ['generate', '--spec', join(project, 'project.yml')], project);
const pinsDirectory = join(project, 'Termfaro.xcodeproj/project.xcworkspace/xcshareddata/swiftpm');
mkdirSync(pinsDirectory, { recursive: true });
copyFileSync(join(project, 'Package.resolved'), join(pinsDirectory, 'Package.resolved'));
// SwiftTerm 1.19.0's reviewed plugin only generates its build/version constants.
// Allow that pinned build tool in this invocation without changing Xcode's global trust settings.
run('xcodebuild', [
  '-project', join(project, 'Termfaro.xcodeproj'), '-scheme', 'Termfaro',
  '-configuration', 'Release', '-sdk', 'iphoneos', '-destination', 'generic/platform=iOS',
  '-derivedDataPath', derivedData, '-clonedSourcePackagesDirPath', join(project, '.build/packages'),
  '-skipPackagePluginValidation', '-onlyUsePackageVersionsFromResolvedFile',
  'CODE_SIGNING_ALLOWED=NO', 'CODE_SIGNING_REQUIRED=NO', 'CODE_SIGN_IDENTITY=', 'build'
]);

const app = join(derivedData, 'Build/Products/Release-iphoneos/Termfaro.app');
const plist = spawnSync('plutil', ['-convert', 'json', '-o', '-', join(app, 'Info.plist')], { encoding: 'utf8' });
if (plist.error) throw plist.error;
if (plist.status !== 0) throw new Error(`无法检查 iOS 应用声明：${plist.stderr}`);
const info = JSON.parse(plist.stdout);
if (!Array.isArray(info.NSBonjourServices) || !info.NSBonjourServices.includes('_termfaro._tcp'))
  throw new Error('iOS 应用缺少 _termfaro._tcp Bonjour 声明，不能导出扫码传输安装包。');
if (typeof info.NSLocalNetworkUsageDescription !== 'string' || info.NSLocalNetworkUsageDescription.trim() === '')
  throw new Error('iOS 应用缺少本地网络权限说明，不能导出扫码传输安装包。');
if (info.CFBundleShortVersionString !== version)
  throw new Error(`iOS 应用版本 ${info.CFBundleShortVersionString} 与打包版本 ${version} 不一致。`);

mkdirSync(artifacts, { recursive: true });
const stage = mkdtempSync(join(artifacts, 'ios-payload-'));
const output = resolve(artifacts, `Termfaro_${version}_ios_unsigned.ipa`);
try {
  const payload = join(stage, 'Payload');
  mkdirSync(payload);
  cpSync(app, join(payload, 'Termfaro.app'), { recursive: true });
  rmSync(output, { force: true });
  run('ditto', ['-c', '-k', '--norsrc', '--noextattr', '--keepParent', payload, output]);
} finally {
  rmSync(stage, { recursive: true, force: true });
}
console.log(`未签名 iOS 包：${output}`);
