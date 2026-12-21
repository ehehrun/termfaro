import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const project = join(root, 'mobile/android');
const artifacts = join(root, 'mobile/.artifacts');
const { version } = JSON.parse(readFileSync(join(root, 'package.json'), 'utf8'));

if (process.argv.length !== 2) throw new Error('此入口构建可手动安装的 Android debug APK，不接受额外参数。');
const command = process.platform === 'win32' ? 'cmd.exe' : './gradlew';
const args = process.platform === 'win32'
  ? ['/d', '/s', '/c', 'gradlew.bat --no-daemon assembleDebug']
  : ['--no-daemon', 'assembleDebug'];
const result = spawnSync(command, args, { cwd: project, stdio: 'inherit' });
if (result.error) throw result.error;
if (result.status !== 0) throw new Error(`Gradle 构建失败 (${result.status})。`);

mkdirSync(artifacts, { recursive: true });
const output = join(artifacts, `Termfaro_${version}_android.apk`);
copyFileSync(join(project, 'app/build/outputs/apk/debug/app-debug.apk'), output);
console.log(`Android 测试安装包：${output}`);
